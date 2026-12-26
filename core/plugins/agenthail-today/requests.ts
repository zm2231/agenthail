// The running service's questions and permissions, in the shared shape. Claude, Codex and ACP prompts already arrive in
// one form there, so this is one handler for all three until each is a plugin of its own.
import { homedir } from "node:os";
import { join } from "node:path";
import type { Answer, Offer, Outcome, Question, Request, RequestHandler } from "@agenthail/api";

export const AGENT = "agenthail";

type GoOption = { readonly id?: string; readonly label: string; readonly description?: string };
type GoQuestion = {
	readonly question: string; readonly multiSelect?: boolean; readonly detail?: string; readonly secret?: boolean;
	readonly options?: readonly GoOption[] | null;
};
type GoField = {
	readonly name: string; readonly title?: string; readonly description?: string; readonly type: "string" | "number" | "integer" | "boolean";
	readonly required?: boolean; readonly multiSelect?: boolean; readonly options?: readonly { readonly value: string; readonly label: string }[];
};
export type GoRequest = {
	readonly id: string; readonly kind: string; readonly tool?: string; readonly title?: string; readonly prompt?: string; readonly detail?: string;
	readonly input?: unknown; readonly questions?: readonly GoQuestion[] | null; readonly createdAt: string;
	readonly elicitation?: { readonly mode?: string; readonly message?: string; readonly url?: string; readonly fields?: readonly GoField[] };
	readonly alwaysAllow?: boolean; readonly alwaysDeny?: boolean; readonly noAllow?: boolean; readonly stoppable?: boolean;
	readonly noReason?: boolean; readonly optionsOnly?: boolean;
};

/** What this request takes, from what the agent said of it; never from which agent it is. */
function offers(from: GoRequest): Offer[] {
	if (from.kind === "input") return ["allow", "deny"];
	if (from.kind === "question") return ["deny"];
	if (from.kind === "ask") return [];
	const all: [Offer, boolean][] = [
		["allow", !from.noAllow], ["always", !from.noAllow && from.alwaysAllow === true], ["deny", true],
		["never", from.alwaysDeny === true], ["stop", from.stoppable === true],
	];
	return all.filter(([, offered]) => offered).map(([offer]) => offer);
}

export function toRequest(chat: string, from: GoRequest): Request {
	const form = from.elicitation;
	const kind = from.kind === "input" ? "form" : from.kind === "question" || from.kind === "ask" ? "question" : "approval";
	return {
		chat,
		id: from.id,
		kind,
		title: from.title || from.prompt || form?.message || from.tool || "",
		detail: from.detail ?? form?.message ?? "",
		tool: from.tool || null,
		input: from.input === undefined || from.input === null ? null : JSON.stringify(from.input),
		// The service names a question by its text.
		questions: (from.questions ?? []).map((one): Question => ({
			id: one.question,
			text: one.question,
			detail: one.detail ?? "",
			many: one.multiSelect === true,
			// Codex marks every question, so one of its without a mark is taken as secret.
			secret: one.secret ?? from.tool === "request_user_input",
			options: (one.options ?? []).map((option) => ({ id: option.id ?? option.label, label: option.label, detail: option.description ?? "" })),
		})),
		fields: (form?.fields ?? []).map((field) => ({
			name: field.name, title: field.title ?? "", detail: field.description ?? "", type: field.type, required: field.required === true, many: field.multiSelect === true,
			options: (field.options ?? []).map(({ value, label }) => ({ id: value, label, detail: "" })),
		})),
		link: form?.url || null,
		offers: offers(from),
		reason: kind === "approval" ? !from.noReason : kind === "question" && !from.optionsOnly,
		typed: !from.optionsOnly,
		partial: from.kind === "ask",
		since: from.createdAt,
	};
}

export function toDecision(request: Request, { offer, answers, values, note }: Answer): object {
	if (request.kind === "approval" && offer === "deny" && note !== "") return { choices: ["reply"], message: note };
	if (offer !== null) return { choices: [offer], ...(note && { message: note }), ...(values.length > 0 && { content: Object.fromEntries(values.map(({ field, value }) => [field, value])) }) };
	const typed = answers.filter(({ words }) => words.trim() !== "").map(({ question, words }) => [question, words]);
	return { choices: answers.flatMap(({ picks }) => picks), answers: Object.fromEntries(typed), ...(note && { message: note }) };
}

/** What a reply says about whether the answer arrived. */
export function toOutcome(status: number, body: { readonly status?: string; readonly error?: { readonly code?: string; readonly message?: string } }): Outcome {
	const code = body.error?.code ?? "";
	const words = body.error?.message ?? `The service replied ${status}.`;
	if (status >= 200 && status < 300)
		return body.status === "submitted" ? { kind: "unsure", words: "The service took it but hasn't confirmed it." } : { kind: "taken", words: "" };
	if (status === 409 && code === "stale") return { kind: "gone", words };
	const released = code === "bad_gateway" && !words.startsWith("the answer may have reached");
	const unsure = status === 504 || (status === 502 && !released) || (status === 409 && code === "action_outcome_unknown");
	return { kind: unsure ? "unsure" : "refused", words };
}

const NOT_SENT = new Set(["ConnectionRefused", "ECONNREFUSED", "ENOTFOUND", "FailedToOpenSocket"]);

export function service() {
	const base = process.env.AGENTHAIL_URL ?? "http://127.0.0.1:7412";
	const file = process.env.AGENTHAIL_TOKEN_FILE ?? join(homedir(), ".agenthail", "dashboard.token");
	const authorization = async () => `Bearer ${(await Bun.file(file).text()).trim()}`;
	return {
		async get(path: string, signal: AbortSignal): Promise<{ status: number; body: unknown }> {
			const reply = await fetch(base + path, { headers: { authorization: await authorization() }, signal });
			return { status: reply.status, body: await reply.json() };
		},
		async act(body: object, key: string, signal: AbortSignal): Promise<Outcome> {
			let headers: Record<string, string>;
			try {
				headers = { authorization: await authorization(), "content-type": "application/json", "idempotency-key": key };
			} catch {
				return { kind: "refused", words: "Agenthail's service isn't set up on this computer." };
			}
			try {
				const reply = await fetch(`${base}/api/v1/actions`, { method: "POST", headers, body: JSON.stringify(body), signal });
				const said = await reply.json().catch(() => null);
				if (said === null && reply.ok) return { kind: "unsure", words: "The service's reply couldn't be read." };
				return toOutcome(reply.status, (said ?? {}) as Parameters<typeof toOutcome>[1]);
			} catch (error) {
				const code = (error as { code?: string }).code ?? "";
				return NOT_SENT.has(code)
					? { kind: "refused", words: "Agenthail's service isn't running." }
					: { kind: "unsure", words: "The connection dropped before the service replied." };
			}
		},
	};
}

export const handler: RequestHandler = {
	agent: AGENT,
	answer: (request, answer, attempt, signal) =>
		service().act({ action: "respond", sessionId: request.chat, requestId: request.id, decision: toDecision(request, answer) }, attempt, signal),
};

type Reading = { readonly chat: string; readonly whole: boolean; readonly requests: Request[] };

/**
 * Reads what is asked now. The list across chats leaves things out without saying so, so it only adds; a chat with a
 * question it no longer lists is read by itself, and only that can close one.
 */
export async function readRequests(known: ReadonlyMap<string, ReadonlySet<string>>, signal: AbortSignal): Promise<{ readings: Reading[]; problem: string | null }> {
	const { get } = service();
	const listed = await get("/api/v1/decisions", signal);
	if (listed.status !== 200) throw new Error(`the service replied ${listed.status} to its list of questions`);
	const { decisions } = listed.body as { decisions: { sessionId: string; requests?: GoRequest[]; requestError?: string }[] };
	const problems: string[] = [];
	const byChat = new Map<string, Request[]>();
	for (const { sessionId, requests, requestError } of decisions) {
		if (requestError) problems.push(requestError);
		byChat.set(sessionId, [...(byChat.get(sessionId) ?? []), ...(requests ?? []).map((one) => toRequest(sessionId, one))]);
	}
	const readings: Reading[] = [];
	for (const chat of new Set([...byChat.keys(), ...known.keys()])) {
		const found = byChat.get(chat) ?? [];
		const ids = new Set(found.map(({ id }) => id));
		if ([...(known.get(chat) ?? [])].every((id) => ids.has(id))) {
			if (found.length > 0) readings.push({ chat, whole: false, requests: found });
			continue;
		}
		const own = await get(`/api/v1/requests?sessionId=${encodeURIComponent(chat)}`, signal).catch(() => null);
		const body = (own?.body ?? {}) as { requests?: GoRequest[] | null; providerError?: string; error?: { code?: string; message?: string } };
		if (own?.status === 200) {
			if (body.providerError) problems.push(body.providerError);
			readings.push({ chat, whole: !body.providerError, requests: (body.requests ?? []).map((one) => toRequest(chat, one)) });
		} else if (own?.status === 404 && body.error?.code === "not_found") {
			readings.push({ chat, whole: true, requests: [] });
		} else {
			problems.push(body.error?.message ?? "a chat's own questions couldn't be read");
			readings.push({ chat, whole: false, requests: found });
		}
	}
	return { readings, problem: problems[0] ?? null };
}
