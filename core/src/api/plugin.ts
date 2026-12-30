// `plugin("acme.polls")` makes every name a plugin declares: `<plugin>.<short>`, as in Pi Roam. Other files of the API call it
// while this one is still loading, so it has nothing at its top but the function.
import { defineDocument, defineRegistry, local } from "@earendil-works/chord";
import type { Schema, Static } from "@earendil-works/pi-schema";
import { setting } from "./kept.ts";
import type { Part } from "./parts.ts";
import { type Ah, server } from "./server.ts";

export function plugin<const P extends string>(name: P) {
	if (!/^[a-z][a-z0-9-]*(\.[a-z][a-z0-9-]*)+$/.test(name)) throw new Error(`"${name}" is no plugin name: write it like acme.polls`);
	const id = <const S extends string>(short: S): `${P}.${S}` => {
		if (!/^[a-z][a-z0-9-]*$/.test(short)) throw new Error(`"${short}" is no short name: lowercase letters, digits and dashes`);
		return `${name}.${short}`;
	};
	return {
		name,
		id,
		local: ((short: string, options: never) => local(id(short), options)) as typeof local,
		document: ((short: string, options: never) => defineDocument(id(short), options)) as typeof defineDocument,
		/** A piece of this plugin others may change. */
		part: <T>(short: string, options: Pick<Part<T>, "check"> = {}): Part<T> => ({ name: id(short), ...options }),
		/** A small value kept for each place. */
		setting: <S extends Schema>(short: string, options: { readonly schema: S; readonly empty: Static<S> }) => setting(id(short), options),
		/** This plugin's `server.ts`: `export default acme.server((ah) => { ... })`. */
		server: (setup: (ah: Ah) => void) => server(name, setup),
		registry: <C, V>(short: string, options: { readonly version: number }) => defineRegistry<C, V>(id(short), options),
	};
}
