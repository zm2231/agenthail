import { $ } from "./dom.js";
import { app } from "./state.js";
import { chosenHolder, renderHolderPicker, sharedHolders, withHolder } from "./holders.js";
import { action, logicalAction, sessionTarget } from "./actions.js";
import { configurePendingSends, enqueueSend } from "./pending-send.js";
import { bindSendStatus, renderSendStatus, returnToComposer } from "./send-status.js";
import { toast } from "./feedback.js";
import { load } from "./dashboard-state.js";
import { selectSession } from "./session-selection.js";
import { deliveryStatusLabel } from "./delivery-labels.js";
import { escape } from "./format.js";
import { rememberToolRow } from "./tool-view.js";
import { waitedOn } from "./presence.js";
import { attachmentSteerRefusal, bindAttachmentEvents, heldAttachments, releaseAttachments, renderAttachments, sendableAttachments } from "./composer-attachments.js";

export function resizeComposer() {
  const input = $("#message");
  if (!input) return;
  const maxHeight = 160;
  input.style.height = "auto";
  const height = Math.min(input.scrollHeight, maxHeight);
  input.style.height = `${height}px`;
  input.style.overflowY = input.scrollHeight > maxHeight ? "auto" : "hidden";
}

export function syncComposerAction() {
  const input = $("#message");
  const sendButton = $("#send");
  const steerButton = $("#steer-message");
  const capabilities = app.history?.capabilities || app.selected?.capabilities || {};
  const busy = app.selected?.status === "busy" && !app.selected.archived;
  const held = app.selected ? heldAttachments(app.selected.id) : [];
  const attached = held.length > 0;
  const steerRefusal = attachmentSteerRefusal(held, capabilities);
  const hasMessage = Boolean(input.value.trim()) || Boolean(app.selected && sendableAttachments(app.selected.id).length);
  const readOnly = Boolean(app.history?.readOnly || app.selected?.readOnly);
  const turnNotice = personNote(capabilities);
  $("#composer-adopt").hidden = readOnly || !turnNotice || !capabilities.lifecycle?.adopt;
  const stopping = busy && capabilities.interrupt && !hasMessage && !attached && !readOnly;
  sendButton.dataset.mode = stopping ? "interrupt" : "send";
  sendButton.querySelector("span:first-child").textContent = stopping ? "Stop" : "Send";
  sendButton.querySelector("span:last-child").textContent = stopping ? "■" : "↑";
  sendButton.disabled = readOnly || (!hasMessage && !stopping);
  steerButton.hidden = !(busy && !app.selected?.waitingOn && capabilities.steer && hasMessage && !steerRefusal && !readOnly);
  steerButton.disabled = steerButton.hidden;
  $("#composer").classList.toggle("is-stopping", stopping);
  $("#composer").classList.toggle("has-steer", !steerButton.hidden);
  renderHolderPicker();
  renderSendStatus();
  renderAttachments();
  if (readOnly) return;
  $("#composer-note").textContent = app.selected?.waitingOn && !app.selected.archived
    ? waitingNote(app.selected)
    : turnNotice
    ? turnNotice
    : busy && steerRefusal
    ? steerRefusal
    : busy
    ? hasMessage
      ? "Send queues this for next. Steer now changes the turn in progress."
      : "This agent is working. Stop ends the current turn."
    : "Ready to send.";
}

export function waitingNote(session) {
  const who = waitedOn(session);
  return `This agent is waiting on ${who}. Messages queue until ${who === "you" ? "you answer" : `${who} answers`} it.`;
}

export function personNote(capabilities) {
  if (capabilities?.personMessage !== "note") return "";
  const remote = capabilities.remoteControl;
  const adopt = capabilities.lifecycle?.adopt;
  const remedy = remote && adopt
    ? " Run /remote-control in its terminal, or open it in Agenthail, to write as yourself."
    : remote
    ? " Run /remote-control in its terminal to write as yourself."
    : adopt
    ? " Open it in Agenthail to write as yourself."
    : "";
  return `What you write reaches this terminal session as a note from Agenthail, not as your own turn.${remedy}`;
}

export async function adoptSelected() {
  const sessionId = app.selected?.id;
  if (!sessionId) return;
  $("#composer-adopt").disabled = true;
  try {
    let result;
    try {
      result = await action("session-adopt", {}, crypto.randomUUID(), sessionId);
    } catch (error) {
      if (error.code !== "session_adopt_needs_consent" || !window.confirm(error.question || "This conversation is open in a terminal. Stop it and open the conversation in Agenthail?")) throw error;
      result = await action("session-adopt", { stopTerminal: true }, crypto.randomUUID(), sessionId);
    }
    toast("Opened in Agenthail. What you write now is your own turn.");
    await load(true);
    await selectSession(result?.result?.session?.id || sessionId);
  } catch (error) {
    toast(error.message);
  } finally {
    $("#composer-adopt").disabled = false;
  }
}

export async function send(requestedAction = "send") {
  const message = $("#message").value.trim();
  const composerAction = requestedAction === "send" ? $("#send").dataset.mode : requestedAction;
  if (composerAction === "interrupt") {
    $("#send").disabled = true;
    try {
      await action("interrupt");
      toast("Current turn stopped.");
      await load(true);
      await selectSession(app.selected.id);
    } catch (error) {
      toast(error.message);
    } finally {
      syncComposerAction();
    }
    return;
  }
  const sessionId = app.selected?.id;
  const attachments = sessionId ? sendableAttachments(sessionId) : [];
  const holding = Boolean(sessionId && heldAttachments(sessionId).length);
  if (!message && !attachments.length) return;
  $("#send").disabled = true;
  $("#steer-message").disabled = true;
  try {
    const [command, ...rest] = message.split(/\s+/);
    const argument = rest.join(" ");
    const commandActions = {
      "/compact": ["compact", {}],
      "/stop": ["interrupt", {}],
      "/steer": ["steer", { message: argument, author: "person" }],
      "/model": ["model", { model: argument }],
      "/goal": ["goal-set", { message: argument }],
      "/name": ["alias", { alias: argument }],
    };
    const commandAction = commandActions[command.toLowerCase()];
    if (commandAction && ["/steer", "/model", "/goal", "/name"].includes(command.toLowerCase()) && !argument)
      throw Error(`${command} needs a value`);
    const steering = composerAction === "steer" || command.toLowerCase() === "/steer";
    const steerRefusal = steering ? attachmentSteerRefusal(heldAttachments(sessionId), app.history?.capabilities || app.selected?.capabilities) : "";
    if (steerRefusal) throw Error(steerRefusal);
    if (commandAction && !steering && holding) throw Error("Send the attached files as a message, or remove them before running a command.");
    if (steering || !commandAction) {
      const sent = attachments;
      const ids = sent.length ? { attachments: sent.map((attachment) => attachment.id) } : {};
      const payload = steering
        ? { message: composerAction === "steer" ? message : argument, author: "person", ...(sent.length ? { busyDelivery: "steer", ...ids } : {}) }
        : { message, author: "person", ...selectedTurnOptions(), ...ids };
      if (!sessionId) throw Error("Choose a conversation first");
      const wire = { action: steering && !sent.length ? "steer" : "send", sessionId, ...withHolder(sessionId, payload) };
      if (enqueueSend(sessionId, wire, message, sent)) {
        clearComposer(sessionId, message, sent);
        return;
      }
      const unstored = await logicalAction(wire.action, wire.action, payload);
      clearComposer(sessionId, message, sent);
      await sendAnswered({ sessionId, wire }, unstored);
      return;
    }
    const result = await action(commandAction[0], commandAction[1]);
    clearComposer(sessionId, message);
    toast(
      result?.result?.waitingOn || result?.result?.evidence === "transport_accepted" || result?.result?.evidence === "queued"
        ? result.result.detail
        : command?.toLowerCase() === "/model" && result?.result?.output
        ? result.result.output
        : `${command} requested.`,
    );
    await load();
    await selectSession(app.selected.id);
  } catch (error) {
    toast(refusalNotice(sessionId, error));
  } finally {
    syncComposerAction();
  }
}

function clearComposer(sessionId, message, sent = []) {
  if (sent.length) releaseAttachments(sessionId, sent);
  if (app.selected?.id === sessionId) {
    if ($("#message").value.trim() === message) $("#message").value = "";
    app.drafts.set(sessionId, $("#message").value);
  } else if (app.drafts.get(sessionId)?.trim() === message) {
    app.drafts.delete(sessionId);
  }
  resizeComposer();
  renderSlashMenu();
}

function refusalNotice(sessionId, error) {
  if (app.selected?.id !== sessionId) return error.message;
  const holders = sharedHolders(app.selected);
  return holders.length && !chosenHolder(sessionId) ? `Open in ${holders.length} terminals. Choose one above, then send.` : error.message;
}

async function sendAnswered(item, result) {
  const session = app.state?.sessions?.find((candidate) => candidate.id === item.sessionId) || app.selected;
  const target = result?.result?.movedTo || sessionTarget(session);
  const status = deliveryStatusLabel(result);
  toast(
    result?.result?.waitingOn || result?.result?.evidence === "failed"
      ? result.result.detail
      : result?.result?.deliveredAs === "note"
      ? `${status} to ${target} as a note from Agenthail, not as your own turn.`
      : result?.result?.evidence === "transport_accepted"
      ? result.result.detail
      : item.wire.action === "steer" || (item.wire.busyDelivery === "steer" && result?.result?.evidence !== "queued")
      ? "Current turn redirected."
      : result?.result?.notice
      ? `${status} to ${target}. ${result.result.notice}`
      : `${status} to ${target}.`,
  );
  await load();
  if (app.selected?.id === item.sessionId) await selectSession(item.sessionId);
}

function sendRefused(item, error) {
  returnToComposer(item);
  toast(refusalNotice(item.sessionId, error));
  syncComposerAction();
}

export function renderSlashMenu() {
  const menu = $("#slash-menu");
  const value = $("#message")?.value.trimStart() || "";
  const query = value.split(/\s/, 1)[0].toLowerCase();
  const choosingModel = value.toLowerCase().startsWith("/model ");
  const visible = value.startsWith("/") && !value.includes(" ");
  const commands = choosingModel
    ? (app.history?.models || []).map((model) => [model.id, model.displayName || model.id, model.description || "", model.default])
    : visible
    ? app.slashCommands.filter(([command]) => command.startsWith(query))
    : [];
  menu.hidden = commands.length === 0;
  menu.innerHTML = commands
    .map(([command, description, detail, isDefault]) => choosingModel
      ? `<button type="button" data-model-option="${escape(command)}"><strong>${escape(description)}</strong><span>${escape(detail || (isDefault ? "Default" : command))}</span></button>`
      : `<button type="button" data-slash="${escape(command)}"><strong>${escape(command)}</strong><span>${escape(description)}</span></button>`)
    .join("");
}

export function selectedTurnOptions() {
  if (app.selected?.surface !== "codex") return {};
  const options = { serviceTier: $("#turn-tier").value };
  if ($("#turn-schema").value.trim()) options.outputSchema = JSON.parse($("#turn-schema").value);
  return options;
}

export function bindComposerEvents() {
  configurePendingSends({ answered: sendAnswered, refused: sendRefused, changed: renderSendStatus });
  bindSendStatus();
  bindAttachmentEvents(syncComposerAction);
  app.drafts.watch?.((sessionId, text, previous) => {
    if (app.selected?.id !== sessionId) return true;
    const input = $("#message");
    if (input.value !== previous) return false;
    input.value = text;
    resizeComposer();
    syncComposerAction();
    return true;
  });
  $("#message").addEventListener("input", () => {
    if (app.selected) app.drafts.set(app.selected.id, $("#message").value);
    resizeComposer();
    renderSlashMenu();
    syncComposerAction();
  });
  $("#steer-message").addEventListener("click", () => send("steer"));
  $("#composer-adopt").addEventListener("click", adoptSelected);
  $("#chat-body").addEventListener("toggle", rememberToolRow, true);
  $("#composer").addEventListener("submit", (event) => {
    event.preventDefault();
    send();
  });
}
