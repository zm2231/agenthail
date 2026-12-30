// Where something applies: everywhere, in one project, or in one chat. Each is inside the one before.

/** `""` is everywhere, `project:<id>` a project by the id its ledger goes by, `chat:<id>` a chat. */
export type Place = string;
export const EVERYWHERE: Place = "";
export const projectPlace = (id: string): Place => `project:${id}`;
export const chatPlace = (id: string): Place => `chat:${id}`;

/** The places something is in, widest first. */
export type Path = readonly Place[];
export const pathTo = ({ project, chat }: { readonly project?: string | null; readonly chat?: string | null } = {}): Path => [
	EVERYWHERE,
	...(project ? [projectPlace(project)] : []),
	...(chat ? [chatPlace(chat)] : []),
];

/** The one of `values` set nearest the end of `path`. */
export function nearest<T>(path: Path, values: ReadonlyMap<Place, T>): T | undefined {
	for (const place of [...path].reverse()) if (values.has(place)) return values.get(place);
	return undefined;
}
