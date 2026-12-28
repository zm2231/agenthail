// The one list of what waits on a person, whichever agent asked.
import { NeedsYou, defineFacet, Sessions } from "@agenthail/api";

export default defineFacet((host) => {
	host.serve(NeedsYou, (_params, self) => {
		const sessions = self.get(Sessions, {});
		return { waiting: self.derive([sessions.all], ([all]) => all.filter((session) => session.request !== null)) };
	});
});
