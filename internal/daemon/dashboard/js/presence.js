import { escape } from "./format.js";

export function statusPill(status) {
  return `<span class="status-pill ${escape(status)}">${escape(statusLabel(status))}</span>`;
}

export function statusLabel(status) {
  return (
    {
      busy: "Working",
      idle: "Ready",
      offline: "Offline",
      unknown: "Unavailable",
      notLoaded: "Unavailable",
    }[status] || status
  );
}

export function backgroundWaiting(session) {
  return session.status !== "busy" && Boolean(session.backgroundTasks?.running);
}

export function waitingPlace(session) {
  const waiting = session?.waitingOn;
  if (!waiting) return "";
  if (waiting.answerable) return "agenthail";
  if (waiting.kind === "dialog") return "dialog";
  const lifecycle = session.capabilities?.lifecycle || {};
  if (lifecycle.stop && lifecycle.resume) return "restart";
  if (session.runtimeKind === "claude-cli") return "terminal";
  return "elsewhere";
}

const waitingLabels = {
  agenthail: "Waiting on you",
  dialog: "Dialog open in its terminal",
  terminal: "Waiting in its terminal",
  restart: "Prompt out of reach",
  elsewhere: "Waiting on you",
};

export function waitedOn(session) {
  return session?.heldByName || "you";
}

export function waitingLabel(session) {
  const label = waitingLabels[waitingPlace(session)];
  return label === "Waiting on you" ? `Waiting on ${waitedOn(session)}` : label;
}

export function usageLimitLabel(session) {
  const resets = Date.parse(session.usageLimit?.resetsAt || "");
  return resets ? `Usage limit, resets ${new Date(resets).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}` : "Usage limit reached";
}

export function limitResumeLabel(session) {
  const stop = session.limitResume;
  if (stop.state !== "waiting") return "Stopped by usage limit";
  const resets = Date.parse(stop.resetsAt || "");
  if (!resets) return "Usage limit reached";
  const at = new Date(resets);
  const sameDay = at.toDateString() === new Date().toDateString();
  return `Usage limit, resets ${at.toLocaleString([], sameDay ? { hour: "numeric", minute: "2-digit" } : { weekday: "short", hour: "numeric", minute: "2-digit" })}`;
}

export function limitLabel(session) {
  return session.limitResume ? limitResumeLabel(session) : session.usageLimit ? usageLimitLabel(session) : "";
}

export function stopLabel(session) {
  const stop = session.status === "busy" ? null : session.turnStop;
  if (!stop) return "";
  return stop.refused ? "Stopped: safeguards refused this conversation; start a new one" : `Stopped: ${stop.reason}`;
}

export const quietAfterMs = 10 * 60 * 1000;

export function quietNote(activity, now = Date.now()) {
  const last = Date.parse(activity?.lastProgressAt || activity?.busySince || "");
  if (!last || now - last < quietAfterMs) return "";
  const parts = [`idle ${shortQuietDuration(now - last)}`];
  if (activity.noProcess) {
    parts.push("no Claude process");
  } else if (activity.tool?.name) {
    parts.push(activity.tool.name);
  }
  return parts.join(" · ");
}

export function shortQuietDuration(ms) {
  const minutes = Math.floor(ms / 60000);
  return minutes < 60 ? `${minutes}m` : `${Math.floor(minutes / 60)}h`;
}

export function quietDuration(ms) {
  const minutes = Math.floor(ms / 60000);
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  return minutes % 60 ? `${hours} hr ${minutes % 60} min` : `${hours} hr`;
}

export function workingLabel(session, now = Date.now()) {
  const finishing = Date.parse(session.activity?.finishingSince || "");
  if (finishing) {
    const elapsed = now - finishing;
    return elapsed >= 60000 ? `Finishing · running hooks · ${quietDuration(elapsed)}` : "Finishing · running hooks";
  }
  const note = quietNote(session.activity, now);
  return note ? `Working · ${note}` : "Working";
}

export function livePlan(session) {
  const plan = session.plan;
  if (!session.open || session.status === "offline" || session.unavailableReason || !plan?.total || plan.done >= plan.total) return null;
  return plan;
}

export function planDetail(plan) {
  const done = `${plan.done} of ${plan.total} tasks done`;
  return plan.current ? `${done} · ${plan.current}` : done;
}

const downHostStates = new Set(["unreachable", "unauthorized", "incompatible"]);

export function hostDown(session) {
  return downHostStates.has(session.host?.state || "");
}

export const unavailable = (session) => hostDown(session) || ["unknown", "notLoaded"].includes(session.status);

export function turnWord(session, now = Date.now()) {
  if (session.display?.kind !== "idle" || !session.display.label || !session.turnState) return "";
  const turn = session.turnState;
  if (turn.source !== "sleep" || !turn.until) return session.display.label;
  const until = new Date(turn.until);
  const day = until.toDateString() === new Date(now).toDateString() ? "" : `${until.toLocaleDateString([], { weekday: "short" })} `;
  const time = until.toLocaleTimeString([], { hour: "numeric", minute: "2-digit", timeZoneName: "short" });
  return `Sleeping until ${day}${time}${turn.reason ? ` · ${turn.reason}` : ""}`;
}

export function presenceLabel(session, now = Date.now()) {
  if (session.archived) return "Archived";
  if (unavailable(session)) return "Unavailable";
  if (session.waitingOn) return waitingLabel(session);
  if (limitLabel(session)) return limitLabel(session);
  if (stopLabel(session)) return stopLabel(session);
  if (backgroundWaiting(session)) return "Waiting on background work";
  if (session.status === "busy") return workingLabel(session, now);
  if (turnWord(session, now)) return turnWord(session, now);
  return (
    {
      working: "Working",
      queued: "Queued",
      open: "Open",
      recent: "Recent",
      lead: "Lead",
    }[session.currentReason] || statusLabel(session.status)
  );
}

export function presenceTone(session) {
  if (session.archived) return "idle";
  if (unavailable(session)) return "unavailable";
  if (session.waitingOn) return "waiting";
  if (stopLabel(session)) return "stopped";
  if (backgroundWaiting(session)) return "background";
  if (session.status === "busy" || session.currentReason === "working") return "active";
  if (["queued", "blocked"].includes(session.currentReason)) return "queued";
  return session.status === "idle" || session.currentReason === "open" ? "idle" : session.status;
}
