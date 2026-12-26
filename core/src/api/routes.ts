// What programs outside the core reach over HTTP: the app, and a phone or a browser later.
import { plugin } from "./plugin.ts";

export type Route = {
	/** `GET /requests` */
	readonly at: string;
	/** Whoever calls holds the core's token. `signal` ends when they hang up or the core stops. */
	handle(request: Request, signal: AbortSignal): Promise<Response>;
};

/** Each plugin contributes its own routes. The first by plugin name keeps a contested one. */
export const Routes = plugin("agenthail.door").registry<readonly Route[], ReadonlyMap<string, Route>>("routes", { version: 1 });
