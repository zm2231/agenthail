// The rules, apart from anything that runs them. Every change takes the next `seq`; nothing older undoes it.
import type { Card, Report, Request } from "@agenthail/api";

export type Book = { id: string; seq: number; floor: number; cards: Card[] };

/** Closed cards kept so a reader that was away learns they closed; further back it gets everything afresh. */
const KEPT = 200;

const same = (a: Request, b: Request) => JSON.stringify(a) === JSON.stringify(b);

/** Nothing of what was asked is kept once it's over; a request that comes back is told in full again. */
export function close(book: Book, card: Card): void {
	const { chat, thread, id, place, kind, since } = card.request;
	const blank = { title: "", detail: "", tool: null, input: null, questions: [], fields: [], link: null, offers: [], reason: false, note: false, blocked: "", typed: false, partial: false };
	touch(book, card, { state: "closed", problem: "", request: { chat, thread, id, place, kind, since, ...blank } });
}

export function touch(book: Book, card: Card, change: Partial<Pick<Card, "state" | "problem" | "request">>): void {
	book.seq += 1;
	Object.assign(card, change, { seq: book.seq });
}

export function report(book: Book, { agent, place, chat, covers, from, requests }: Report, newKey: () => string): void {
	// A read from before the book was started again knows nothing about its order.
	if (from > book.seq) return;
	const name = ({ thread, id }: Request) => JSON.stringify([thread, id]);
	const listed = new Set(requests.map(name));
	const known = new Map(book.cards.filter((card) => card.agent === agent).map((card) => [name(card.request), card]));
	for (const request of requests) {
		const card = known.get(name(request));
		if (!card) {
			book.seq += 1;
			const made: Card = { key: newKey(), agent, seq: book.seq, state: "open", problem: "", request };
			book.cards.push(made);
			known.set(name(request), made);
		} else if (card.seq > from) {
			// The read began before this card's last change.
		} else if (card.state === "closed") {
			touch(book, card, { state: "open", problem: "", request });
		} else if (!same(card.request, request)) {
			touch(book, card, { request });
		}
	}
	const covered = ({ kind, chat: at, place: on }: Request) =>
		covers === "chat" ? kind !== "stop" && at === chat : covers === "stops" && kind === "stop" && on === place;
	for (const card of known.values())
		// One being sent waits for its own result.
		if (covered(card.request) && !listed.has(name(card.request)) && card.seq <= from && (card.state === "open" || card.state === "unsure"))
			close(book, card);
	prune(book);
}

export function prune(book: Book): void {
	const closed = book.cards.filter(({ state }) => state === "closed").sort((a, b) => a.seq - b.seq);
	const drop = new Set(closed.slice(0, Math.max(0, closed.length - KEPT)).map(({ key }) => key));
	if (drop.size === 0) return;
	book.floor = Math.max(book.floor, ...closed.filter(({ key }) => drop.has(key)).map(({ seq }) => seq));
	book.cards = book.cards.filter(({ key }) => !drop.has(key));
}

export function changes(book: Book, after: number): { seq: number; whole: boolean; cards: Card[] } {
	const whole = after < book.floor || after > book.seq || after <= 0;
	return { seq: book.seq, whole, cards: book.cards.filter((card) => (whole ? card.state !== "closed" : card.seq > after)) };
}
