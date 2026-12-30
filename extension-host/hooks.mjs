// Every module an extension or plugin imports from its own folder is loaded fresh on each reload. What it imports of
// Agenthail is the one copy the host runs.
const OURS = {
  '@agenthail/api': new URL('./core/api/index.ts', import.meta.url).href,
  '@agenthail/kernel': new URL('./core/here.ts', import.meta.url).href,
};

export async function resolve(specifier, context, next) {
  if (Object.hasOwn(OURS, specifier)) return { url: OURS[specifier], shortCircuit: true };
  const resolved = await next(specifier, context);
  const parent = context.parentURL ? new URL(context.parentURL) : null;
  const generation = parent?.searchParams.get('agenthail-load');
  if (!generation || !resolved.url.startsWith('file:')) return resolved;
  const url = new URL(resolved.url);
  const root = parent.searchParams.get('agenthail-root');
  if (!root || !url.pathname.startsWith(root)) return resolved;
  url.searchParams.set('agenthail-load', generation);
  url.searchParams.set('agenthail-root', root);
  return { ...resolved, url: url.href };
}
