// The running service's questions and permissions, in the shared shape. Claude, Codex and ACP prompts already arrive in
// one form there, so this is one handler for all three until each is a plugin of its own.
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { homedir } from "node:os";
import { join } from "node:path";
import type { Answer, Offer, Question, Report, Request, RequestHandler, Told } from "@agenthail/api";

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

/** A chat on another computer is listed as `<computer>::<chat>`; the second half stays when it moves. */
const address = (chat: string) => {
	const at = chat.indexOf("::");
	return { chat, thread: at < 0 ? chat : chat.slice(at + 2), place: at < 0 ? "" : chat.slice(0, at) };
};

export function toRequest(chat: string, from: GoRequest): Request {
	const form = from.elicitation;
	// Codex marks every question secret or not, and no other ask does: this is one it asked without stopping.
	const later = from.kind === "ask" && from.questions?.some(({ secret }) => typeof secret === "boolean") ? from.questions : null;
	const kind = from.kind === "input" ? "form" : from.kind === "question" || from.kind === "ask" ? "question" : "approval";
	return {
		...address(chat),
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
		reason: kind !== "form" && from.kind !== "ask" && !from.noReason,
		// An ask is answered by a message, which has room for a note; a prompt the agent holds open takes its answers alone.
		note: from.kind === "ask" && !from.optionsOnly,
		blocked: later && later.some(({ secret }) => secret) ? "Codex would show this secret in the chat. Answer it in Codex." : "",
		typed: !from.optionsOnly,
		partial: from.kind === "ask" && !later,
		since: from.createdAt,
	};
}

/** What the list of chats says one waits on. */
export type Wait = { readonly chat: string; readonly kind: string; readonly since: string; readonly open: readonly string[]; readonly answerable: boolean };

/** A prompt only the terminal it's in can answer: shown, so nobody waits on it unseen. */
const elsewhere = ({ chat, kind, since, open }: Wait): Request => ({
	...toRequest(chat, { id: open[0] ?? "waiting", kind: kind === "question" || kind === "input" ? kind : "approval", createdAt: since, title: "Waiting for you where it runs" }),
	offers: [],
	blocked: "Answer this where the chat runs.",
});

/** What a chat stopped on, as the service tells one stop from the next: a turn has its own key, the rest reuse theirs. */
const stopId = ({ key, kind, reason, since }: Decision) => (kind === "turn" ? key : createHash("sha256").update(JSON.stringify([key, reason, since ?? ""])).digest("hex").slice(0, 16));

/** A chat that stopped and waits for the person, or work parked on them. */
export function toStop(place: string, item: Decision): Request {
	return {
		...address(item.sessionId ?? ""),
		place,
		id: stopId(item),
		kind: "stop",
		title: item.workTitle || item.sessionAlias || item.sessionName || "",
		detail: item.reason,
		tool: null, input: null, questions: [], fields: [], link: null,
		offers: ["dismiss"],
		reason: false, note: false, blocked: "", typed: false, partial: false,
		since: item.since ?? "",
	};
}

export function toDecision(request: Request, { offer, answers, values, note }: Answer): object {
	if (request.kind === "approval" && offer === "deny" && note !== "") return { choices: ["reply"], message: note };
	// A box left empty is left out, unless "" is one of its choices.
	const filled = values.filter(({ field, value }) => value !== "" || request.fields.some(({ name, options }) => name === field && options.some(({ id }) => id === "")));
	if (offer !== null) return { choices: [offer], ...(note && { message: note }), ...(offer === "allow" && request.fields.length > 0 && { content: Object.fromEntries(filled.map(({ field, value }) => [field, value])) }) };
	const typed = answers.filter(({ words }) => words.trim() !== "").map(({ question, words }) => [question, words]);
	return { choices: answers.flatMap(({ picks }) => picks), answers: Object.fromEntries(typed), ...(note && { message: note }) };
}

type Reply = {
	readonly status?: string;
	readonly result?: { readonly receipt?: { readonly status?: string } };
	readonly error?: { readonly code?: string; readonly message?: string };
};

/**
 * How a failed answer reads when it may have got there: the service says so, or Codex never confirmed what it was sent. The
 * same agents failing to say what they ask, before anything is sent, reads otherwise. A wait cut short reads the same on
 * either side of sending: it's taken as not sent, which keeps the person's words, and Codex takes one answer whatever comes next.
 */
const MAYBE = /^(the answer may have reached|delivery outcome is unknown|no confirmation from Codex|answer Codex:)/;

/** What a reply says about whether the answer arrived. */
export function toOutcome(status: number, body: Reply): Told {
	const code = body.error?.code ?? "";
	const words = body.error?.message ?? `The service replied ${status}.`;
	if (status >= 200 && status < 300) {
		if (body.status === "submitted") return { kind: "unsure", words: "The service took it but hasn't confirmed it." };
		// The service has settled the question; what's left is a message it follows up itself.
		const sent = body.result?.receipt?.status;
		if (sent === "submitted" || sent === "unknown") return { kind: "taken", words: "Agenthail has it, but can't tell yet whether the chat got it." };
		return { kind: "taken", words: sent === "failed" ? "Agenthail has it, but couldn't get it to the chat." : "" };
	}
	if (status === 409 && code === "stale") return { kind: "gone", words };
	// The service keeps a reply for its attempt, and an attempt repeated only hears it again.
	if (status === 409 && code === "action_outcome_unknown") return { kind: "unsure", words, spent: true };
	if (status === 502) return MAYBE.test(words) ? { kind: "unsure", words, spent: true } : { kind: "refused", words };
	return { kind: status === 504 ? "unsure" : "refused", words };
}

/** What the service says of a chat it can answer nothing for, whether or not that chat is asking. */
const NOT_HERE = "this session's requests are not answered through Agenthail";
const NOT_SENT = new Set(["ConnectionRefused", "ECONNREFUSED", "ENOTFOUND", "FailedToOpenSocket"]);

export function service() {
	const base = process.env.AGENTHAIL_URL ?? "http://127.0.0.1:7412";
	const file = process.env.AGENTHAIL_TOKEN_FILE ?? join(homedir(), ".agenthail", "dashboard.token");
	const authorization = async () => `Bearer ${(await readFile(file, "utf8")).trim()}`;
	return {
		async get(path: string, signal: AbortSignal): Promise<{ status: number; body: unknown }> {
			const reply = await fetch(base + path, { headers: { authorization: await authorization() }, signal });
			return { status: reply.status, body: await reply.json() };
		},
		async act(body: object, key: string, signal: AbortSignal): Promise<Told> {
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
				const { code: outer, cause } = error as { code?: string; cause?: { code?: string } };
				const code = cause?.code ?? outer ?? "";
				return NOT_SENT.has(code)
					? { kind: "refused", words: "Agenthail's service isn't running." }
					: { kind: "unsure", words: "The connection dropped before the service replied." };
			}
		},
	};
}

export type Decision = {
	readonly key: string; readonly group: string; readonly kind: string; readonly reason: string; readonly sessionId?: string;
	readonly sessionAlias?: string; readonly sessionName?: string; readonly workItem?: string; readonly workTitle?: string; readonly since?: string;
	readonly requests?: readonly GoRequest[] | null; readonly requestError?: string;
};

const decisionsPath = (place: string) => `/api/v1/decisions${place && `?host=${encodeURIComponent(place)}`}`;

async function listDecisions(place: string, signal: AbortSignal): Promise<readonly Decision[]> {
	const { status, body } = await service().get(decisionsPath(place), signal);
	const { decisions, error } = body as { decisions?: Decision[]; error?: { message?: string } };
	if (status !== 200 || !Array.isArray(decisions)) throw new Error(error?.message ?? `the service replied ${status}`);
	return decisions;
}

async function dismiss({ chat, place, id }: Request, attempt: string, signal: AbortSignal): Promise<Told> {
	// Setting a chat aside names the chat, not what it stopped on, so make sure it is still this.
	const now = await listDecisions(place, signal).catch(() => null);
	if (now === null) return { kind: "refused", words: "The chat couldn't be checked, so nothing was changed." };
	const item = now.find((one) => stopId(one) === id);
	if (!item) return { kind: "gone", words: "This already changed." };
	const target = item.kind === "parked" ? { workItem: item.workItem, host: place } : { sessionId: chat };
	return service().act({ action: "dismiss-decision", ...target }, attempt, signal);
}

async function respond(request: Request, answer: Answer, attempt: string, signal: AbortSignal): Promise<Told> {
	const { chat, id } = request;
	const told = await service().act({ action: "respond", sessionId: chat, requestId: id, decision: toDecision(request, answer) }, attempt, signal);
	if (told.kind !== "unsure" || !told.spent) return told;
	// The agent lists what it still waits on, so one still there took no answer.
	const own = await service().get(`/api/v1/requests?sessionId=${encodeURIComponent(chat)}`, signal).catch(() => null);
	const { requests } = (own?.status === 200 ? own.body : {}) as { requests?: GoRequest[] | null };
	return requests?.some((one) => one.id === id) ? { kind: "refused", words: told.words } : told;
}

export const handler: RequestHandler = {
	agent: AGENT,
	answer: (request, answer, attempt, signal) =>
		request.kind === "stop"
			? dismiss(request, attempt, signal)
			: respond(request, answer, attempt, signal),
};

export type Place = { readonly place: string; readonly name: string; readonly problem: string | null };

/** This computer and those paired with it. */
export async function readPlaces(signal: AbortSignal): Promise<Place[]> {
	const { status, body } = await service().get("/api/v1/hosts", signal);
	const { host, hosts } = body as { host?: { name: string }; hosts?: { id: string; name: string; state: string }[] | null };
	if (status !== 200 || !host) throw new Error(`the service replied ${status} to its list of computers`);
	return [
		{ place: "", name: host.name, problem: null },
		...(hosts ?? []).map(({ id, name, state }) => ({
			place: id, name, problem: state === "connected" ? null : state === "incompatible" ? "It runs another version of Agenthail." : "It can't be reached.",
		})),
	];
}

type Reading = Pick<Report, "place" | "covers" | "chat" | "requests">;

/**
 * Reads what one computer's chats ask, telling `tell` as it goes. The list across chats leaves questions out without
 * saying so, so it never closes one: a chat whose question it no longer lists is read by itself, and so is one
 * that waits on something it doesn't show, which also hears why.
 */
export async function readPlace(place: string, known: readonly Request[], waits: readonly Wait[], signal: AbortSignal, tell: (reading: Reading) => Promise<unknown>): Promise<string | null> {
	const listed = await listDecisions(place, signal);
	const problems = listed.flatMap(({ requestError }) => requestError || []);
	const asked = listed.flatMap(({ sessionId, requests }) => (sessionId ? (requests ?? []).map((one) => toRequest(sessionId, one)) : []));
	const stops = listed.filter((one) => !one.requests?.length && !one.requestError && one.kind !== "review" && one.group !== "review");
	await tell({ place, covers: "stops", chat: "", requests: [...asked, ...stops.map((one) => toStop(place, one))] });

	const found = new Set(asked.map(({ chat, id }) => `${chat} ${id}`));
	const missing = new Set([
		...known.filter(({ kind, chat, id }) => kind !== "stop" && !found.has(`${chat} ${id}`)).map(({ chat }) => chat),
		...waits.filter(({ chat, open }) => address(chat).place === place && (open.length === 0 || open.some((id) => !found.has(`${chat} ${id}`)))).map(({ chat }) => chat),
	]);
	for (const chat of missing) {
		const own = await service().get(`/api/v1/requests?sessionId=${encodeURIComponent(chat)}`, signal).catch(() => null);
		const body = (own?.body ?? {}) as { requests?: GoRequest[] | null; providerError?: string; error?: { code?: string; message?: string } };
		const only = waits.filter((wait) => wait.chat === chat && !wait.answerable).map(elsewhere);
		if (own?.status === 200) {
			if (body.providerError) problems.push(body.providerError);
			await tell({ place, covers: body.providerError ? "nothing" : "chat", chat, requests: [...(body.requests ?? []).map((one) => toRequest(chat, one)), ...only] });
		} else if (own?.status === 404 && body.error?.code === "not_found") {
			await tell({ place, covers: "chat", chat, requests: [] });
		} else if (own?.status === 400 && body.error?.message === NOT_HERE) {
			// The service holds nothing for such a chat, so what its terminal waits on is all there is.
			await tell({ place, covers: "chat", chat, requests: only });
		} else {
			problems.push(body.error?.message ?? "A chat's own questions couldn't be read.");
		}
	}
	return problems[0] ?? null;
}
