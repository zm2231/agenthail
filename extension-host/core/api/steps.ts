// The steps work goes through on a project's ledger, as its pages show them.
import type { Part } from "./parts.ts";

export const PHASES = ["scope", "build", "review", "verify", "check", "ship"] as const;
export type Phase = (typeof PHASES)[number];

/**
 * Agenthail works out the phase work is in from what happens to it. A step says how that's shown: work is on the last step
 * of its phase whose `tag`, if it has one, is among the work's labels.
 */
export type Step = { readonly id: string; readonly label: string; readonly phase: Phase; readonly tag?: string };

const MOST = 12;
const LONGEST = 24;

export const LedgerSteps: Part<readonly Step[]> = {
	name: "agenthail.ledger.steps",
	check: (steps) => {
		if (!Array.isArray(steps) || steps.length === 0) return "there has to be a step";
		if (steps.length > MOST) return `there can be at most ${MOST} steps`;
		const ids = new Set<string>();
		let at = 0;
		for (const { id, label, phase, tag } of steps as readonly Step[]) {
			if (typeof id !== "string" || !/^[a-z0-9][a-z0-9-]{0,39}$/.test(id)) return `"${id}" is no step id: lowercase letters, digits and dashes`;
			if (ids.has(id)) return `two steps are called ${id}`;
			ids.add(id);
			if (typeof label !== "string" || label.trim() === "" || /[\r\n]/.test(label) || [...label].length > LONGEST) return `the label of ${id} must be one line of at most ${LONGEST} characters`;
			const now = PHASES.indexOf(phase);
			if (now < 0) return `"${phase}" is no phase; they are ${PHASES.join(", ")}`;
			if (now < at) return `${id} comes after a step of a later phase`;
			at = now;
			if (tag !== undefined && (typeof tag !== "string" || tag.trim() === "")) return `the tag of ${id} is empty`;
		}
		return (steps as readonly Step[]).some(({ tag }) => tag === undefined) ? null : "one step has to be without a tag, for work that has none of them";
	},
};
