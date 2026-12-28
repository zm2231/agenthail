// `plugin("acme.polls")` makes every name a plugin declares: `<plugin>.<short>`, as in Pi Roam.
import { defineDocument, defineRegistry, local } from "@earendil-works/chord";

const PLUGIN = /^[a-z][a-z0-9-]*(\.[a-z][a-z0-9-]*)+$/;
const SHORT = /^[a-z][a-z0-9-]*$/;

export function plugin<const P extends string>(name: P) {
	if (!PLUGIN.test(name)) throw new Error(`"${name}" is no plugin name: write it like acme.polls`);
	const id = <const S extends string>(short: S): `${P}.${S}` => {
		if (!SHORT.test(short)) throw new Error(`"${short}" is no short name: lowercase letters, digits and dashes`);
		return `${name}.${short}`;
	};
	return {
		name,
		id,
		local: ((short: string, options: never) => local(id(short), options)) as typeof local,
		document: ((short: string, options: never) => defineDocument(id(short), options)) as typeof defineDocument,
		registry: <C, V>(short: string, options: { readonly version: number }) => defineRegistry<C, V>(id(short), options),
	};
}
