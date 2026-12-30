// A part is a named piece of a feature that plugins may change: a list of steps, a set of buttons, a function. A change
// takes the part as it is and returns it as it should be, so adding, adjusting and replacing are one thing.
import { defineRegistry } from "@earendil-works/chord";
import type { Path, Place } from "./places.ts";

export type Part<T> = {
	readonly name: string;
	/** Why a changed value can't be used, or null. One that can't is left out, and the part stays as it was. */
	readonly check?: (value: T) => string | null;
	readonly "~type"?: T;
};

export type Change = { readonly part: string; readonly make: (now: never, path: Path) => unknown };
export const change = <T>(part: Part<T>, make: (now: T, path: Path) => T): Change => ({ part: part.name, make: make as Change["make"] });

export type Changer = {
	/** The name in its plugin.json. */
	readonly plugin: string;
	/** Where its folder is: a project's plugin changes nothing outside that project. */
	readonly home: Place;
	readonly changes: readonly Change[];
};
/** What each plugin changes. */
export const PartChanges = defineRegistry<readonly Change[], readonly Changer[]>("agenthail.parts.changes", { version: 1 });

export type Skipped = { readonly plugin: string; readonly part: string; readonly why: string };

/** Nothing a change is given can be altered in place, so one that fails halfway leaves no trace. */
function frozen<T>(value: T): T {
	if (Array.isArray(value) || (typeof value === "object" && value !== null && Object.getPrototypeOf(value) === Object.prototype)) {
		if (!Object.isFrozen(value)) Object.freeze(value);
		for (const inner of Object.values(value)) frozen(inner);
	}
	return value;
}

/** `base` with every change that applies along `path`: widest place first, then by plugin name. */
export function resolve<T>(
	part: Part<T>, base: T, path: Path, changers: readonly Changer[], on: (changer: Changer, path: Path) => boolean, skipped: (one: Skipped) => void,
): T {
	let value = frozen(base);
	for (const place of path)
		for (const changer of changers.filter(({ home }) => home === place).sort((a, b) => a.plugin.localeCompare(b.plugin))) {
			if (!on(changer, path)) continue;
			for (const one of changer.changes) {
				if (one.part !== part.name) continue;
				const skip = (why: string) => skipped({ plugin: changer.plugin, part: part.name, why });
				try {
					const next = (one.make as (now: T, path: Path) => T)(value, path);
					const wrong = next === undefined ? "it returned nothing" : part.check?.(next);
					if (wrong) skip(wrong);
					else value = frozen(next);
				} catch (error) {
					skip(error instanceof Error ? error.message : String(error));
				}
			}
		}
	return value;
}
