// What an agent asks a person: one shape for every agent. A handler turns its agent's own prompts into `Request`s and
// an `Answer` back into what that agent takes; each request says what it can be answered with.
import { arr, bool, int, method, num, obj, str } from "@earendil-works/chord";
import { nullable, oneOf, type Static, union } from "@earendil-works/pi-schema";
import { plugin } from "./plugin.ts";

const requests = plugin("agenthail.requests");

export const Offer = oneOf(["allow", "always", "deny", "never", "stop", "dismiss"]);
export type Offer = Static<typeof Offer>;

const Option = obj({ id: str(), label: str(), detail: str() });

export const Question = obj({
	/** Unique within its request. */
	id: str(),
	text: str(),
	detail: str(),
	many: bool(),
	/** What is typed is shown nowhere and stored nowhere. */
	secret: bool(),
	options: arr(Option),
});
export type Question = Static<typeof Question>;

export const Field = obj({
	name: str(),
	title: str(),
	detail: str(),
	type: oneOf(["string", "number", "integer", "boolean"]),
	required: bool(),
	many: bool(),
	options: arr(Option),
});

export const Request = obj({
	/** Where the chat is now: what a message to it is sent to. Changes when the chat moves to another computer. */
	chat: str(),
	/** The chat itself, wherever it is. With `id` it names the request. */
	thread: str(),
	/** The agent's own id for it. */
	id: str(),
	/** The computer it was read from; "" is this one. */
	place: str(),
	/** `stop`: the chat stopped and waits for the person. A message to the chat answers it; "dismiss" sets it aside. */
	kind: oneOf(["approval", "question", "form", "stop"]),
	title: str(),
	detail: str(),
	tool: nullable(str()),
	/** The tool's own input as JSON text, for a card that draws it. */
	input: nullable(str()),
	questions: arr(Question),
	fields: arr(Field),
	link: nullable(str()),
	/** The decisions this agent takes on this request. */
	offers: arr(Offer),
	/** Whether "deny" may carry a reason. */
	reason: bool(),
	/** Whether an answer may carry a note beside it. */
	note: bool(),
	/** Why it can't be answered from here, or "". */
	blocked: str(),
	/** Whether a question takes typed words, or only its options. */
	typed: bool(),
	/** Whether some questions may be left out. */
	partial: bool(),
	since: str(),
});
export type Request = Static<typeof Request>;

export const Answer = obj({
	offer: nullable(Offer),
	/** Per question, the ids of the options picked or the words typed. */
	answers: arr(obj({ question: str(), picks: arr(str()), words: str() })),
	/** A form's values. */
	values: arr(obj({ field: str(), value: union([str(), num(), bool(), arr(str())]) })),
	/** A reason for "deny", or a note with an answer. */
	note: str(),
});
export type Answer = Static<typeof Answer>;

export const Card = obj({
	/** Permanent: the same for as long as the request is known, and never used again. */
	key: str(),
	agent: str(),
	/** The change that last touched this card; a higher one is newer. */
	seq: int(),
	/** `unsure`: an answer may have arrived. */
	state: oneOf(["open", "sending", "unsure", "closed"]),
	/** Why the last answer did not simply work. */
	problem: str(),
	request: Request,
});
export type Card = Static<typeof Card>;

/** What became of an answer. Only `refused` promises that nothing was sent. */
export const Outcome = obj({ kind: oneOf(["taken", "refused", "gone", "unsure"]), words: str() });
export type Outcome = Static<typeof Outcome>;

/**
 * One agent's side. `attempt` is the same for a repeat of the same answer. Whatever the attempt, the agent's side must
 * take one answer per request: a second is `gone`.
 */
export type Told = Outcome & {
	/** This attempt has had its last word: repeating it would only hear the same, so the next try is a new attempt. */
	readonly spent?: boolean;
};
export type RequestHandler = {
	readonly agent: string;
	answer(request: Request, answer: Answer, attempt: string, signal: AbortSignal): Promise<Told>;
};
export const RequestHandlers = requests.registry<RequestHandler, ReadonlyMap<string, RequestHandler>>("handlers", { version: 1 });

/** One computer an agent's chats are on, and why it could not be read. */
export const Source = obj({ agent: str(), place: str(), name: str(), problem: nullable(str()) });
export type Source = Static<typeof Source>;

export const Changes = obj({
	/** Which book `seq` counts in; a new one starts over. */
	book: str(),
	seq: int(),
	/** The cards are all there are; drop any not listed. Otherwise they are only what changed. */
	whole: bool(),
	cards: arr(Card),
	sources: arr(Source),
});

const Report = obj({
	agent: str(),
	place: str(),
	/**
	 * What this read is everything of; only that closes what it leaves out. `chat`: what `chat` asks. `stops`: the
	 * stopped chats of `place`.
	 */
	covers: oneOf(["nothing", "chat", "stops"]),
	chat: str(),
	/** `seq` as it was when the read began: older news never undoes newer. */
	from: int(),
	requests: arr(Request),
});
export type Report = Static<typeof Report>;

export const Requests = requests.local("all", {
	version: 1,
	params: {},
	members: {
		seq: int(),
		/** Everything not closed, oldest first. */
		open: arr(Card),
		/** Everywhere read so far; one with a problem may be asking something not shown. */
		sources: arr(Source),
		/** What changed after `after` in `book`; everything when that book is another one. */
		changes: method(obj({ book: str(), after: int() }), Changes),
		answer: method(obj({ key: str(), answer: Answer }), Outcome),
		report: method(Report),
		/** Everywhere an agent's chats are, replacing what it said before. */
		setSources: method(obj({ agent: str(), sources: arr(Source) })),
	},
});

/** An answer with nothing in it, to fill in. */
export const answerWith = (part: Partial<Answer>): Answer => ({ offer: null, answers: [], values: [], note: "", ...part });

function fits({ type, many, options }: Request["fields"][number], value: Answer["values"][number]["value"]): boolean {
	const offered = (one: unknown) => typeof one === "string" && (options.length === 0 || options.some(({ id }) => id === one));
	if (many) return Array.isArray(value) && value.every(offered);
	if (type === "boolean") return typeof value === "boolean";
	if (type === "number") return typeof value === "number" && Number.isFinite(value);
	if (type === "integer") return Number.isInteger(value);
	return offered(value);
}

/** Why `answer` cannot answer `request`, or null. The same for every agent. */
export function answerProblem(request: Request, answer: Answer): string | null {
	const { offer, answers, values, note } = answer;
	if (request.blocked !== "") return request.blocked;
	if (offer !== null && !request.offers.includes(offer)) return `This can't be answered with "${offer}".`;
	const answering = answers.some(({ picks, words }) => picks.length > 0 || words.trim() !== "");
	if (offer !== null && offer !== "allow" && (answering || values.length > 0)) return "Answer it or turn it down, not both.";
	if (request.kind === "stop") return offer === null ? "Send the chat a message instead." : null;
	if (request.kind === "approval") {
		if (offer === null) return "Choose allow or deny.";
		if (answering) return "This asks for a decision, not an answer.";
		if (note !== "" && !(offer === "deny" && request.reason)) return "A reason can't be sent with this.";
		return null;
	}
	if (note.trim() !== "" && !(offer === "deny" ? request.reason : request.note)) return "A note can't be sent with this.";
	if (request.kind === "form") {
		if (offer === null) return "Accept or decline.";
		if (offer !== "allow") return null;
		if (answering) return "Fill in the form instead.";
		const given = new Map(values.map(({ field, value }) => [field, value]));
		if (given.size !== values.length || values.some(({ field }) => !request.fields.some(({ name }) => name === field))) return "This form has changed.";
		// An empty box is no answer, unless "" is one of the choices.
		for (const { name, options } of request.fields) if (given.get(name) === "" && !options.some(({ id }) => id === "")) given.delete(name);
		const missing = request.fields.find(({ name, required }) => required && !given.has(name));
		if (missing) return `"${missing.title || missing.name}" is needed.`;
		const wrong = request.fields.find((field) => given.has(field.name) && !fits(field, given.get(field.name)!));
		return wrong ? `"${wrong.title || wrong.name}" doesn't take that.` : null;
	}
	if (offer !== null) return null;
	const given = new Set<string>();
	for (const { question: id, picks, words } of answers) {
		const question = request.questions.find((one) => one.id === id);
		if (!question || given.has(id)) return "That question is no longer asked.";
		if (picks.some((pick) => !question.options.some((option) => option.id === pick))) return "That choice is no longer offered.";
		if (!question.many && picks.length > 1) return `Pick one for "${question.text}".`;
		const typed = words.trim() !== "";
		if (typed && !request.typed) return "This takes only the choices shown.";
		// Some agents would keep one and drop the other without a word.
		if (typed && picks.length > 0) return `Pick or write for "${question.text}", not both.`;
		if (typed || picks.length > 0) given.add(id);
	}
	const left = request.questions.find(({ id }) => !given.has(id));
	if (left && !request.partial) return `Answer "${left.text}" too.`;
	if (given.size === 0 && note.trim() === "") return "Answer at least one question.";
	return null;
}
