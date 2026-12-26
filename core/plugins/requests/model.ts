// The rules, apart from anything that runs them. Every change takes the next `seq`; nothing older undoes it.
import type { Card, Report, Request } from "@agenthail/api";

export type Book = { seq: number; floor: number; cards: Card[] };

/** Closed cards kept so a reader that was away learns they closed; further back it gets everything afresh. */
const KEPT = 200;

const same = (a: Request, b: Request) => JSON.stringify(a) === JSON.stringify(b);

export function touch(book: Book, card: Card, change: Partial<Pick<Card, "state" | "problem" | "request">>): void {
	book.seq += 1;
	Object.assign(card, change, { seq: book.seq });
}

export function report(book: Book, { agent, chat, whole, from, requests }: Report, newKey: () => string): void {
	// A read from before the book was started again knows nothing about its order.
	if (from > book.seq) return;
	const listed = new Set(requests.map(({ id }) => id));
	const known = new Map(book.cards.filter((card) => card.request.chat === chat && card.agent === agent).map((card) => [card.request.id, card]));
	for (const request of requests) {
		if (request.chat !== chat) continue;
		const card = known.get(request.id);
		if (!card) {
			book.seq += 1;
			const made: Card = { key: newKey(), agent, seq: book.seq, state: "open", problem: "", request };
			book.cards.push(made);
			known.set(request.id, made);
		} else if (card.seq > from) {
			// The read began before this card's last change.
		} else if (card.state === "closed") {
			touch(book, card, { state: "open", problem: "", request });
		} else if (!same(card.request, request)) {
			touch(book, card, { request });
		}
	}
	if (whole)
		for (const card of known.values())
			// One being sent waits for its own result.
			if (!listed.has(card.request.id) && card.seq <= from && (card.state === "open" || card.state === "unsure"))
				touch(book, card, { state: "closed", problem: "" });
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
