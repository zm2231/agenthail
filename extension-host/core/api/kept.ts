// What plugins keep: settings, each with a place, and the switches that turn a plugin on or off somewhere.
import { arr, method, obj, str } from "@earendil-works/chord";
import { compile, nullable, type Schema, type Static } from "@earendil-works/pi-schema";
import { local } from "@earendil-works/chord";
import type { Part } from "./parts.ts";
import { nearest, type Path, type Place } from "./places.ts";

/** A small value a plugin keeps for each place. The nearest one set applies. */
export type Setting<T> = { readonly name: string; readonly empty: T; readonly read: (text: string) => T | undefined };

export function setting<S extends Schema>(name: string, { schema, empty }: { readonly schema: S; readonly empty: Static<S> }): Setting<Static<S>> {
	const valid = compile(schema);
	return {
		name,
		empty,
		read: (text) => {
			const value: unknown = JSON.parse(text);
			// One saved in an older shape counts as not set.
			return valid.check(value) ? (value as Static<S>) : undefined;
		},
	};
}

export const Row = obj({ name: str(), place: str(), value: str() });
export type Row = Static<typeof Row>;

const SkippedChange = obj({ plugin: str(), part: str(), why: str() });

export const Kept = local("agenthail.kept", {
	version: 1,
	params: {},
	members: {
		rows: arr(Row),
		/** Changes left out because they failed. */
		skipped: arr(SkippedChange),
		/** Saves a value as JSON, or with null goes back to what applies from further out. */
		set: method(obj({ name: str(), place: str(), value: nullable(str()) })),
	},
});

export function valueAt<T>(rows: readonly Row[], { name, empty, read }: Setting<T>, path: Path): T {
	const set = new Map<Place, T>();
	for (const row of rows) {
		if (row.name !== name) continue;
		const value = read(row.value);
		if (value !== undefined) set.set(row.place, value);
	}
	return nearest(path, set) ?? empty;
}

export const switchName = (plugin: string) => `switch/${plugin}`;

/** Whether `plugin` counts along `path`: on unless it was turned off there or further out. */
export function isOn(rows: readonly Row[], plugin: string, path: Path): boolean {
	const set = new Map(rows.filter(({ name }) => name === switchName(plugin)).map(({ place, value }) => [place, value === "true"]));
	return nearest(path, set) ?? true;
}

export type { Part };
