import { clipText } from '@zmerchant/browser-tabs';

const WIDTHS = [300, 60];

function bytes(value) {
  const json = JSON.stringify(value);
  return Buffer.byteLength(json) + 5 * (json.match(/[<>&\u2028\u2029]/g)?.length ?? 0) + 1;
}

function shortened({ dialog, ...tab }, width) {
  return {
    ...tab,
    url: clipText(tab.url, width),
    title: clipText(tab.title, width),
    ...(dialog ? { dialog: { ...dialog, message: clipText(dialog.message, width) } } : {}),
  };
}

export function fitTabs({ tabs }, limit = Infinity) {
  const total = entries => entries.reduce((sum, tab) => sum + bytes(tab), 0);
  let fitted = tabs;
  for (const width of WIDTHS) {
    if (total(fitted) <= limit) return { tabs: fitted };
    fitted = tabs.map(tab => shortened(tab, width));
  }
  let used = 0;
  const kept = fitted.filter(tab => (used += bytes(tab)) <= limit);
  if (kept.length === fitted.length) return { tabs: fitted };
  return { tabs: kept, omitted: `${fitted.length - kept.length} newer tabs are left out; close some of these to see them.` };
}
