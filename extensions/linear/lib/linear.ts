export type Fetch = (path: string, init: { method: string; headers?: Record<string, string>; body?: unknown; signal?: AbortSignal }) => Promise<{ status: number; ok: boolean; json(): any; text(): string }>;

export type LinearState = { id: string; name: string; type: string };

export type LinearComment = { id: string; body: string; createdAt: string; author: string };

export type LinearIssue = {
  id: string;
  identifier: string;
  title: string;
  description: string;
  url: string;
  updatedAt: string;
  teamId: string;
  state: LinearState;
  labels: string[];
  comments: LinearComment[];
};

const COMMENT_FIELDS = "nodes { id body createdAt user { name } botActor { name } } pageInfo { hasNextPage endCursor }";

const ISSUE_FIELDS = `
  id identifier title description url updatedAt
  team { id }
  state { id name type }
  labels(first: 50) { nodes { name } }
  comments(first: 100) { ${COMMENT_FIELDS} }
`;

const ID_CHUNK = 50;
const COMMENT_PAGES = 50;

function commentOf(c: any): LinearComment {
  return { id: c.id, body: c.body ?? "", createdAt: c.createdAt, author: c.user?.name ?? c.botActor?.name ?? "someone" };
}

export class LinearError extends Error {
  code: string;
  constructor(code: string, message: string) {
    super(message);
    this.code = code;
  }
}

function issueOf(raw: any): LinearIssue {
  return {
    id: raw.id,
    identifier: raw.identifier,
    title: raw.title ?? "",
    description: raw.description ?? "",
    url: raw.url ?? "",
    updatedAt: raw.updatedAt,
    teamId: raw.team?.id ?? "",
    state: { id: raw.state?.id ?? "", name: raw.state?.name ?? "", type: raw.state?.type ?? "" },
    labels: (raw.labels?.nodes ?? []).map((l: any) => l.name ?? ""),
    comments: (raw.comments?.nodes ?? []).map(commentOf),
  };
}

// An identifier such as ABC-12, or an issue's URL, which carries it.
export function issueRef(input: string): string {
  const trimmed = input.trim();
  const fromURL = trimmed.match(/linear\.app\/[^/]+\/issue\/([A-Za-z0-9]+-\d+)/);
  const ref = fromURL ? fromURL[1] : trimmed;
  if (!/^[A-Za-z0-9]+-\d+$/.test(ref)) throw new LinearError("invalid", `${input} is not a Linear issue id such as ABC-12 or its URL`);
  return ref.toUpperCase();
}

export class Linear {
  private fetch: Fetch;

  constructor(fetch: Fetch) {
    this.fetch = fetch;
  }

  async request(operationName: string, query: string, variables: Record<string, unknown>, signal?: AbortSignal): Promise<any> {
    const response = await this.fetch("/graphql", { method: "POST", headers: { "Content-Type": "application/json" }, body: { operationName, query, variables }, signal });
    let body: any;
    try {
      body = response.json();
    } catch {
      throw new LinearError("linear", `Linear answered HTTP ${response.status} without JSON`);
    }
    if (response.status === 401 || response.status === 403) throw new LinearError("refused", "Linear refused the key; name it again with agenthail extensions key linear api");
    if (body?.errors?.length) throw new LinearError("linear", `Linear: ${body.errors.map((e: any) => e.message).join("; ")}`);
    if (!response.ok) throw new LinearError("linear", `Linear answered HTTP ${response.status}`);
    return body.data;
  }

  async team(key: string, id: string): Promise<{ id: string; key: string; states: LinearState[] }> {
    const fields = "id key states { nodes { id name type } }";
    const team = id
      ? (await this.request("LinearTeam", `query LinearTeam($id: String!) { team(id: $id) { ${fields} } }`, { id })).team
      : (await this.request("LinearTeams", `query LinearTeams($key: String!) { teams(filter: { key: { eq: $key } }) { nodes { ${fields} } } }`, { key })).teams?.nodes?.[0];
    if (!team) throw new LinearError("not_found", `no Linear team ${key || id} for this key`);
    return { id: team.id, key: team.key, states: team.states?.nodes ?? [] };
  }

  async issue(ref: string, signal?: AbortSignal): Promise<LinearIssue | null> {
    const data = await this.request("LinearIssue", `query LinearIssue($id: String!) { issue(id: $id) { ${ISSUE_FIELDS} } }`, { id: ref }, signal);
    return data.issue ? this.withAllComments(data.issue, signal) : null;
  }

  async updatedSince(issueIds: string[], since: string, signal?: AbortSignal): Promise<LinearIssue[]> {
    const query = `query LinearUpdated($ids: [ID!]!, $since: DateTimeOrDuration!) {
      issues(first: ${ID_CHUNK}, filter: { id: { in: $ids }, updatedAt: { gt: $since } }) {
        nodes { ${ISSUE_FIELDS} } pageInfo { hasNextPage } } }`;
    const issues: LinearIssue[] = [];
    for (let at = 0; at < issueIds.length; at += ID_CHUNK) {
      const data = await this.request("LinearUpdated", query, { ids: issueIds.slice(at, at + ID_CHUNK), since }, signal);
      if (data.issues?.pageInfo?.hasNextPage) throw new LinearError("linear", "Linear answered more issues than were asked for");
      for (const raw of data.issues?.nodes ?? []) issues.push(await this.withAllComments(raw, signal));
    }
    return issues;
  }

  private async withAllComments(raw: any, signal?: AbortSignal): Promise<LinearIssue> {
    const issue = issueOf(raw);
    let page = raw.comments?.pageInfo;
    for (let n = 0; page?.hasNextPage; n++) {
      if (n >= COMMENT_PAGES) throw new LinearError("linear", `${issue.identifier} has more than ${COMMENT_PAGES * 100} comments to read`);
      const query = `query LinearComments($id: String!, $after: String!) { issue(id: $id) { comments(first: 100, after: $after) { ${COMMENT_FIELDS} } } }`;
      const data = await this.request("LinearComments", query, { id: issue.id, after: page.endCursor }, signal);
      const comments = data.issue?.comments;
      issue.comments.push(...(comments?.nodes ?? []).map(commentOf));
      page = comments?.pageInfo;
    }
    return issue;
  }

  async setState(issueId: string, stateId: string): Promise<void> {
    const data = await this.request("LinearSetState", `mutation LinearSetState($id: String!, $state: String!) { issueUpdate(id: $id, input: { stateId: $state }) { success } }`, { id: issueId, state: stateId });
    if (!data.issueUpdate?.success) throw new LinearError("linear", "Linear did not change the issue's state");
  }

  async comment(issueId: string, body: string): Promise<string> {
    const data = await this.request("LinearComment", `mutation LinearComment($issue: String!, $body: String!) { commentCreate(input: { issueId: $issue, body: $body }) { success comment { id } } }`, { issue: issueId, body });
    if (!data.commentCreate?.success) throw new LinearError("linear", "Linear did not add the comment");
    return data.commentCreate.comment.id;
  }

  // Linear keeps one attachment per URL on an issue, so attaching again updates it.
  async attach(issueId: string, url: string, title: string): Promise<void> {
    const data = await this.request("LinearAttach", `mutation LinearAttach($issue: String!, $url: String!, $title: String!) { attachmentCreate(input: { issueId: $issue, url: $url, title: $title }) { success } }`, { issue: issueId, url, title });
    if (!data.attachmentCreate?.success) throw new LinearError("linear", "Linear did not attach the link");
  }

  // Asking for an issue by an id Linear does not know fails, where a filter
  // finds nothing.
  async issueById(id: string): Promise<LinearIssue | null> {
    const data = await this.request("LinearIssueById", `query LinearIssueById($id: ID!) { issues(first: 1, filter: { id: { eq: $id } }) { nodes { ${ISSUE_FIELDS} } } }`, { id });
    const raw = data.issues?.nodes?.[0];
    return raw ? this.withAllComments(raw) : null;
  }

  // id is a UUID the caller chooses, so a create whose answer was lost can be
  // found instead of made again.
  async create(input: { id: string; teamId: string; projectId?: string; title: string; description: string }): Promise<LinearIssue> {
    const query = `mutation LinearCreate($input: IssueCreateInput!) { issueCreate(input: $input) { success issue { ${ISSUE_FIELDS} } } }`;
    const data = await this.request("LinearCreate", query, { input });
    if (!data.issueCreate?.success) throw new LinearError("linear", "Linear did not create the issue");
    return this.withAllComments(data.issueCreate.issue);
  }
}
