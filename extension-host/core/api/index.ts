// What plugins import. Chord stays behind this file: a plugin never names it, so a Chord release that breaks
// something is fixed here once.

import { arr, defineRegistry, local, obj, str } from "@earendil-works/chord";
import { nullable, oneOf, type Static } from "@earendil-works/pi-schema";

export { arr, bool, defineDocument, defineRegistry, int, local, method, obj, sleep, str } from "@earendil-works/chord";
export { type Ctx, defineFacet } from "@earendil-works/chord";
export { compile, nullable, oneOf } from "@earendil-works/pi-schema";
export { plugin } from "./plugin.ts";
export * from "./places.ts";
export * from "./parts.ts";
export * from "./steps.ts";
export { isOn, Kept, Row, type Setting, switchName, valueAt } from "./kept.ts";
export * from "./plugins.ts";
export type { Ah, Running } from "./server.ts";
export * from "./requests.ts";
export * from "./routes.ts";

/** A conversation with an agent, wherever the agent runs. `request` says what it needs from a person. */
export const Session = obj({
	key: str(),
	agent: str(),
	title: str(),
	place: nullable(str()),
	state: oneOf(["idle", "working", "offline"]),
	request: nullable(str()),
	lastActive: str(),
});
export type Session = Static<typeof Session>;

/**
 * Where sessions come from. Each agent plugin contributes the sessions it knows, as a value that changes; the core
 * never asks which agent it is.
 */
export const SessionSources = defineRegistry<readonly Session[], readonly Session[]>("agenthail.session-sources", {
	version: 1,
});

/** Every session, newest activity first. */
export const Sessions = local("agenthail.sessions", { version: 1, params: {}, members: { all: arr(Session) } });

/** Every session waiting on a person. */
export const NeedsYou = local("agenthail.needs-you", { version: 1, params: {}, members: { waiting: arr(Session) } });
