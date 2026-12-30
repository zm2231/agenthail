// The plugins running, and how the parts they change come out.
import { arr, bool, defineRegistry, local, obj, str } from "@earendil-works/chord";
import { nullable, type Static } from "@earendil-works/pi-schema";
import type { Part } from "./parts.ts";
import type { Path } from "./places.ts";

export type PartsAt = { at<T>(part: Part<T>, base: T, path: Path): T };
/** Reads any part, with its changes. */
export const Parts = defineRegistry<PartsAt, PartsAt>("agenthail.parts", { version: 1 });

export const PluginInfo = obj({
	/** The name in its plugin.json. */
	name: str(),
	title: str(),
	description: str(),
	/** `""` for everywhere, else its project. */
	home: str(),
	folder: str(),
	/** Whether its code may run. A project's plugin waits until the person allows it. */
	allowed: bool(),
	running: bool(),
	problem: nullable(str()),
});
export type PluginInfo = Static<typeof PluginInfo>;
export const Plugins = local("agenthail.plugins", { version: 1, params: {}, members: { all: arr(PluginInfo) } });
