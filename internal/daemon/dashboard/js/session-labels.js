import { backgroundWaiting, limitLabel, statusLabel, stopLabel, waitingLabel, workingLabel } from "./presence.js";
import { timeAgo } from "./format.js";

export const rawDisplayName = (session) =>
  session?.alias
    ? `@${session.alias}`
    : session?.name || session?.id || "Untitled conversation";

export function displayName(session) {
  const raw = rawDisplayName(session);
  const repository = raw.match(/^https?:\/\/[^/]+\/([^/\s]+)\/([^/\s]+)/);
  return repository ? `${repository[1]} / ${repository[2]}` : raw;
}

export function conversationMeta(session, model = "") {
  const parts = [session.archived ? "Archived" : session.waitingOn ? waitingLabel(session) : session.limitResume || session.usageLimit ? limitLabel(session) : stopLabel(session) ? stopLabel(session) : backgroundWaiting(session) ? "Waiting on background work" : session.status === "busy" ? workingLabel(session) : session.display?.kind === "idle" && session.display.label && session.turnState ? session.display.label : statusLabel(session.status), `${session.queueCount || 0} queued`];
  if (session.status !== "busy") parts.push(`last active ${timeAgo(session.lastActive)}`);
  const shown = model || session.settings?.model;
  if (shown) parts.push(shown);
  if (session.settings?.effort) parts.push(`effort ${session.settings.effort}`);
  if (session.settings?.permission) parts.push(`mode ${session.settings.permission}`);
  const configRoot = session.claudeConfigRoot;
  if (configRoot?.name && (configRoot.name !== "default" || configRoot.signedInAs)) parts.push(configRoot.signedInAs ? `config folder ${configRoot.name} · currently signed in as ${configRoot.signedInAs}` : `config folder ${configRoot.name}`);
  return parts.join(" · ");
}
