import { escape } from "./format.js";

export function limitSwitchButton(offer) {
  const name = offer.label || offer.account;
  const title = offer.reason ? ` title="${escape(offer.reason)}"` : "";
  return `<button data-limit-switch="${escape(offer.account)}" data-limit-switch-name="${escape(name)}"${title} type="button">Switch to ${escape(name)}</button>`;
}
