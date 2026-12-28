// The session list: whatever the agent plugins contribute, in one order.
import { defineFacet, SessionSources, Sessions } from "@agenthail/api";

export default defineFacet((host) => {
	host.serve(SessionSources, {
		compose: (table) => {
			const byKey = new Map<string, (typeof table)[number]["value"][number]>();
			for (const { value } of table) for (const session of value) if (!byKey.has(session.key)) byKey.set(session.key, session);
			return [...byKey.values()].sort((a, b) => b.lastActive.localeCompare(a.lastActive));
		},
	});
	host.serve(Sessions, (_params, self) => ({
		all: self.derive([self.registry(SessionSources)], ([sessions]) => [...sessions]),
	}));
});
