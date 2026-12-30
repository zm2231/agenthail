# Extensions

An extension adds a page, background jobs, event handlers and existing web
apps to Agenthail without changing the daemon. Each one is a folder in
`~/.agenthail/extensions/<id>/`. The daemon serves its page and checks who may
use it, and a supervised Node process, the extension host, runs its server
code.

## Layout

```
~/.agenthail/extensions/<id>/
  extension.json   {"label": "Forge", "description": "...", "capabilities": ["read.all"]}
  server.ts        export default function (ah) { ... }
  ui.html          the page, served at / on the extension's own port
  assets/          files the page loads, served at /assets/... there
```

An id is 1 to 40 characters, a lowercase letter followed by lowercase
letters, digits or dashes. A folder without `extension.json` is ignored. A
folder whose manifest has unknown fields, no label or an unknown capability,
or that lacks `server.ts`, is listed as `invalid` with the reason.

Only `ui.html` and regular files under `assets/` are served; `server.ts`,
`extension.json` and anything else in the folder are not. A symlink under
`assets/` that leaves `assets/` is refused.

## The server file

The host imports `server.ts` with Node's built-in type stripping, so it may use
type annotations but no syntax that needs compiling (enums, namespaces,
parameter properties). Imports of the extension's own files are loaded fresh
on every reload. The default export receives
the API and may return a cleanup function, called before the next reload.

| Member | What it does |
|---|---|
| `ah.id`, `ah.dir` | The extension's id and folder |
| `ah.action(name, handler)` | Registers an action the page calls. `handler(input, {caller})` returns JSON. `caller.kind` is `person`, `device`, `host` or, for `agenthail extensions call` run inside a session, `session`; `caller.actor` names who it was. |
| `ah.source({name, everySeconds, timeoutSeconds, collect, views})` | Registers a source: data a page shows (below). `views: true` also lets agents' views read it (`agenthail.source(id, name)`, see [views](views.md)); leave it off for anything private. |
| `ah.sources()` | Every source's stored state, `{name: {name, state, value, at, error, errorAt, tookMs}}` |
| `ah.job({name, everySeconds, run})` | Registers a background job. The daemon runs it once the extension loads and then every `everySeconds` (at least 60) after the previous run ends, never two at once, for at most 10 minutes. |
| `ah.on(type, handler)` | Receives daemon events of `type`, or every event for `'*'`: `{id, type, timestamp, entityId, data}`, the same as `/api/v1/events`. Only an extension that holds `read.all` receives events. |
| `ah.call(tool, args)` | Calls an Agenthail tool as the extension (below) and returns its result, or throws an error with `code` and `message`. A write gets a fresh `clientRequestId` unless one is given. |
| `ah.tool({name, description, inputSchema, run})` | Offers a tool to agent sessions (below). |
| `ah.fetch(mount, path, init)` | Requests `path` on the upstream of one of the extension's approved mounts, with the mount's key (below). `init` takes `method`, `headers`, `body` and `signal`; a body that is not a string is sent as JSON. The request stops when `signal` fires (throwing code `aborted`), and after 45 s in any case (code `timeout`), so pass a source's `signal` to stop with its collection. Returns `{status, ok, headers, text(), json(), bytes()}`, or throws an error with `code` and `message`. |
| `ah.badge(value, {mount})` | Sets the badge the apps show on the extension's entry, or with `mount` on that mount's entry. `value` is a whole number (0 clears it, above 9999 shows `9999+`), text of up to 8 characters, or `null` to clear it. Returns the badge as shown, or throws an error with `code` and `message`. The daemon keeps the latest value at once and publishes `extension.badge` `{id}` at most once every 2 seconds per extension, the last change always included. |
| `ah.db` | The shared SQLite store (`node:sqlite` `DatabaseSync`, WAL), `~/.agenthail/extensions-data/store.db` |
| `ah.table(name)` | `<id>_<name>` with dashes as underscores: the name an extension's own tables use |
| `ah.change(part, make, {project})` | Changes a named part of Agenthail, such as `'agenthail.ledger.steps'`: `make` gets it as it is and returns it as it should be. With `project`, a ledger key, only there. The person turns an extension's changes off with `agenthail plugins off <id>` (see [plugins](../../extension-host/README.md)). |
| `ah.log(...)` | A line in the extension host's log |

Register actions, sources, jobs and handlers while the default export runs;
later calls are refused. Sources and jobs share one set of names.

## Sources

A source is how a page shows data without waiting for it. The daemon runs
`collect({signal, now})` like a job: once the extension loads, again after
every reload or undo (so new code is collected at once, not after an
interval), and every `everySeconds` (at least 10, 60 if omitted) after the
previous run ends, never two at once. A run is stopped after `timeoutSeconds`,
a whole number below `everySeconds` and at most 30 (by default the smaller of
30 and one less than the interval); `signal` aborts then. A collector that
ignores `signal` still holds its source, through reloads too: no other run of
it starts until that one settles, and the daemon tries again every second, so
the next run starts as soon as it does. The host stores the
JSON result, at most 512 KiB, in the extension's table `<id>__sources` with
when it was collected and how long it took. A run that throws or times out
records its error beside the last good value instead of replacing it. When a
run ends the daemon publishes `extension.source` with `{extension, source,
ok}`.

Pages read sources from their own port, with the `read` scope like the
page's own files:

| Request | Answer |
|---|---|
| `GET /s` | `{sources: [{name, state, at, error, errorAt, tookMs, everySeconds}]}`, without values |
| `GET /s?name=<name>` | `{source: {name, state, value, at, error, errorAt, tookMs, everySeconds}}` |

`state` is `collecting` before the first run ends, `ok`, or `failed` (with the
last good `value`, if any).

Every extension shares one store, so one extension can read another's tables.
Keeping to `ah.table` names is what lets Agenthail find and remove an
extension's data.

## Tools for agent sessions

An extension that holds `tools` offers each tool it registers to every agent
session on this host as `ext_<id>_<name>`, at most 64 characters. Extensions
are never offered each other's tools. `inputSchema` is a JSON Schema object
with `type: "object"` (that alone if omitted); the daemon advertises it and
checks only that the arguments are a JSON object of at most 64 KiB.

Each tool's listing (name, description and schema) may encode to 2048 bytes
and all extensions' tools together to 8192, beside the built-in tools' pinned
size. Extensions are counted in id order, and one that would pass either limit
offers none of its tools; `agenthail extensions list` and the dashboard say
why. The MCP endpoint is stateless and sends no `list_changed`, so a session
sees tools added or removed when it next starts or resumes, and a call to a
tool no longer offered is refused. While a reload runs, sessions are offered
no extension tools.

`run(input, {caller, ah})` gets `caller` as `{kind: "session", sessionId,
actor}`. `ctx.ah.call` uses a token that lives for the call (at most 60
seconds) and acts as the calling session, with the same tool list as
`ah.call` and only the session's capabilities the extension's own allow:
`read.*` if it holds `read.all`, `control.*` if it holds `control.all`, and
`requests.answer` if both hold it. Writes through it are the session's. The
result is limited to 16 KiB like any tool's; an error thrown without a `code`
answers `tool_failed`.

## The page

The page is plain HTML and ES modules, with no build step. It reaches its
server through `/_ah.js`:

```html
<script type="module">
  import { action } from '/_ah.js';
  const health = await action('health', { verbose: true });
</script>
```

`action(name, input)` posts to `/a/<name>` and returns the handler's
result, or throws an error with `code`.

`source(name, render)` calls `render` at once with `{state: 'collecting'}` or
what is already stored, fetches the source on its own, and calls `render`
again whenever `extension.source` names it, and every 30 seconds so ages stay
current. Each source is fetched separately, so none waits on another.
`sources({name: render, ...})` watches several, and `age(state)` words a
state as "updated 2 min ago", "collecting" or "failed 1 min ago: ...,
showing 5 min old". The seeded recipes build every page this way. Inline scripts and styles are allowed;
the page may fetch only its own origin and may be framed only by itself and
the dashboard. The dashboard's own pages still refuse every frame.

## The page's own origin

Each extension with a page gets a port of its own on `127.0.0.1`, assigned
the way a mount's is (below), kept in
`~/.agenthail/extensions-data/mounts.json` under the extension's id while it
has a page. Ports are origins, so the browser keeps a page from reading
another extension's routes, the dashboard's API, or a mount. The dashboard's
own listener serves no extension pages. While remote access is on the port is
published in Tailscale Serve at `https://<machine>.<tailnet>.ts.net:<port>`,
like a mount's. The extensions view gives each page as `{port, entry,
published}`, the shape of a mount, so the dashboard and the apps build both
URLs the same way and refuse an unpublished one over https.

### Which port

A page, a mount or a paired host's entry gets its port the first time it is
served, and keeps it: the daemon records it and binds the same port after every
restart, so the origin, and whatever the browser keeps for it, stays put. The
dashboard and the apps build each URL from the port the extensions view gives,
so they follow any change.

- **First assignment.** The system picks a free port, so every daemon on one
  computer, including scratch and test daemons, gets ports no other listener
  holds. Ports recorded earlier are kept.
- **A pinned pool.** `AGENTHAIL_EXTENSION_PORT_BASE` makes this daemon take the
  first free port of 200 from that base for pages and mounts, and
  `AGENTHAIL_REMOTE_EXTENSION_PORT_BASE` does the same for paired hosts'
  entries, for a firewall or tailnet rule that names ports. The daemon reads
  both when it starts. For a value that is not a number, does not fit between
  1024 and 65535, covers the dashboard's port, or overlaps the other pool, it
  logs why and lets the system pick.
- **A recorded port in use.** When another process holds a recorded port,
  the page or mount shows `port <n> is in use by pid <pid> (<command>)`, the
  log names the holder once, and the daemon binds the port on its next sync
  (every 10 seconds) once it is free. A port the system assigned comes from
  the range outgoing connections also use, so after a restart a short-lived
  connection can hold it for a moment.
- **Off.** `AGENTHAIL_EXTENSION_PORTS=off` serves no page, mount or paired
  host's entry, records no port, and gives each one the error
  `extension ports are off on this daemon`. Use it for a scratch or test
  daemon, which then listens on nothing but its dashboard.

The port serves only its own extension:

| Request | |
|---|---|
| `GET /`, `GET /assets/...` | the page and its files |
| `GET /_ah.js` | the page SDK, with the event cursor when it was served |
| `POST /a/<name>` | an action (`control` scope) |
| `GET /s`, `GET /s?name=<name>` | sources, as above |
| `GET /events?after=<cursor>` | the event stream, holding only `extension.changed` and `extension.source` for this extension, and `stream.reset` |

Every request is checked as a mount's is: the dashboard cookie or a paired
device's token, `read` for GET and HEAD, `control` for anything else, and
with the cookie alone a write must come from the port's own origin. A request
whose Host is neither loopback nor this machine's tailnet name gets 421.
Ports share a site, so the browser sends the dashboard cookie to each of them;
it is `HttpOnly` and `SameSite=Strict`, so a page can neither read nor replace
it. A page may still send a blind GET to another port, so no GET route on the
dashboard or on an extension port changes anything; a test sends every one
and fails on any change. A page is framed only by itself and the dashboard.

## Signing in an app's web view

The Mac and iPhone apps open pages and mounts in a web view, which cannot send
a bearer token with every request a page makes. An app posts its own token to
`POST /api/v1/web-session` and gets back a cookie to set:
`{"name": "agenthail_web", "value", "path": "/", "expiresAt", "scopes"}`.

- Only a bearer can start one; a cookie cannot. Its scopes are `read` and
  `control`, less any the minting token lacks.
- It lasts 12 hours and lives in the daemon's memory, so a daemon restart
  ends it. Every request authenticates the minting token again, so revoking
  that device ends its web sessions at their next request.
- It counts only on extension ports: on a page's port for the whole page,
  its actions, sources and events, and on a mount's port for the whole mount,
  `read` for GET and HEAD and `control` otherwise. The dashboard's port never
  takes it: an API path answers 401, and the dashboard serves no `/x/` paths.
  The mount never passes it to the app.

## Extensions on paired hosts

The Mac app holds a credential only for its own daemon, so that daemon opens
a paired host's pages and mounts for it.

- `GET /api/v1/extensions?host=<id or name>` reads the host's list with the
  pairing and gives each page and mount, and each built-in page under
  `builtIn` such as the Work page, a port of this daemon's own on
  `127.0.0.1`, assigned as above. It is kept in
  `~/.agenthail/extensions-data/remote-ports.json` under
  `<host>/<extension>`, `<host>/<extension>/mount/<name>` or
  `<host>/<built-in id>`. `published` is
  always false there. An entry the host does not publish on its tailnet name
  comes back with no port and `Not published on <host>.` An extension or
  mount whose name breaks the id rules or repeats an earlier one, or a built-in page this daemon does
  not have, is left out, so no entry can take another's port.
- A port keeps its number while the host still lists the entry, including
  while the host is unreachable. It is freed when a read of the host's list
  no longer has the entry, or when the host is unpaired.
- Each port admits requests as an extension port does: loopback names only,
  and this daemon's `agenthail_web` cookie or a bearer, with `read` for GET
  and HEAD and `control` otherwise. It drops every cookie the browser sent,
  and its `Authorization` headers when any of them holds a token that signs
  in to this daemon under any scheme, or when together they hold more than
  eight space-separated parts. Anything else, such as the key placeholder
  `Bearer agenthail-key` or a key the person typed into the app, goes on to
  the host, which swaps in a keyed mount's key and drops its own tokens as it
  does for its own pages. It adds a web session the daemon
  minted on the host with the pairing token (renewed an hour before it
  expires, and minted again once when the host answers 401), and forwards to
  `https://<host's tailnet name>:<host's port>`, pinned to the host's tailnet
  address the way the pairing is, and only while the host's last version
  probe vouched for it. Streams and websockets pass through; an open
  websocket ends within a second of that lapsing, of the host being paired
  again, or of it being unpaired.
- Cookies the host's app sets stay in a jar for that port alone and go back
  only to it; the browser never sees them, since every port shares the
  `127.0.0.1` cookie site.
- History, Undo and Build reach the host with `?host=`
  (`GET /api/v1/extensions/history`, `POST
  /api/v1/extensions/history/<rev>/undo`, `POST /api/v1/extensions/build`).
  The builder is a session on that host, working in its folder; the Mac app's
  Build on <host> opens it, and the host's list is read again once it starts.
- A host's `extension.changed` and `extension.badge` events do not travel
  over the pairing, so the Mac app rereads a paired host's list every 30
  seconds while the Apps hub is open or one of that host's entries is
  pinned.

## Entries in the apps

The apps list every page and mount in an Extensions hub. An extension asks
for an entry of its own, a sidebar entry on the Mac and a tab on iPhone and
iPad, with `app`, on the manifest for its page or on a mount for that mount:

```json
{"label": "Board", "app": {"label": "Board", "icon": "chart.bar.xaxis", "order": 1}}
```

| Field | Meaning |
|---|---|
| `label` | Up to 40 characters; the extension's or mount's label when omitted |
| `icon` | An SF Symbol name (lowercase words joined by dots); an unknown name shows a generic icon |
| `order` | A whole number from -1000 to 1000; lower comes first |

The person decides what is pinned: a declared entry is offered, any entry can
be pinned, and the rest stay in the hub. `GET /api/v1/extensions` carries
`app` and `badge` on each extension and mount.

## Mounting an existing web app

A mount puts a web app that already runs somewhere, such as a proxy's console
or a service's dashboard, behind Agenthail on a port of its own, so the app
keeps its own origin and paths and needs no change:

```json
{
  "label": "Forge",
  "mounts": [
    {"name": "console", "label": "Proxy console", "upstream": "http://100.124.126.9:8317",
     "entry": "/management.html", "signin": "assets/console-signin.js"}
  ]
}
```

| Field | Meaning |
|---|---|
| `name` | 1 to 40 characters, a lowercase letter followed by lowercase letters, digits or dashes |
| `label` | What the dashboard calls it |
| `upstream` | The app's origin, `http` or `https`, with no path |
| `entry` | The path the dashboard opens, `/` if omitted; it may carry a query or `#fragment` |
| `signin` | Optional: a script under `assets/` that signs the app in (below) |
| `keyScheme` | Optional: how the key goes in `Authorization`: `bearer` (the default) as `Bearer <key>`, or `raw` as the key alone, for an API that takes it that way |
| `app` | Optional: asks the apps to offer this mount an entry of its own (below) |

A mount serves nothing until the person approves it, and approval covers the
upstream it names: pointing the mount at another upstream waits for a new
approval. Each approved mount listens on `127.0.0.1` on a port of its own
([which port](#which-port)) that it keeps while the extension declares it, recorded in
`~/.agenthail/extensions-data/mounts.json`. While remote access is on, the
daemon publishes each mount's port in Tailscale Serve at
`https://<machine>.<tailnet>.ts.net:<port>`, and removes it when remote access
goes off or the mount goes away; it never removes a route it did not publish,
and Funnel is refused. `agenthail dashboard remote off` withdraws the mounts'
routes before it returns, itself when the daemon is not running. The dashboard's Extensions tab lists each page and
mount in its launcher and opens the one you pick beside it.

Every request to a mount is checked the way a page's is: the dashboard cookie or
a paired device's token, `read` for GET and HEAD, `control` for anything else,
and with the cookie alone a write must come from the mount's own origin. A
request whose Host is neither loopback nor this machine's tailnet name gets
421, and a connection upgrade (WebSocket) must come from the mount's own
origin. On the way to the app the daemon removes Agenthail's cookie and token
and the Referer, sets Origin to the app's, and passes only the app's own
cookies. On the way back it renames each cookie the app sets to
`ah_<id>_<mount>_<name>` without its Domain, so apps on other ports of the same
host cannot read each other's cookies. It drops `X-Frame-Options`, the app's
`frame-ancestors` and `Access-Control-*` headers, allows the dashboard to frame
the app, and rewrites a redirect to the app's own origin into a path.

### Keys

An app that needs a key gets it from the daemon, never from the page. The
person names where the key is kept:

```
agenthail extensions key <id> <mount> --key-file <path>
agenthail extensions key <id> <mount> --key-env <name>
agenthail extensions key <id> <mount> --keychain-service <service> --keychain-account <account>
agenthail extensions key <id> <mount> --key-command -- <argv...>
agenthail extensions key <id> <mount> --clear
```

`approvals.json` records only that place, bound to the mount's approved
upstream. Approving a new upstream forgets it, so a key never reaches an app it
was not given for. The daemon reads the key when a request needs it and keeps
it in memory for a minute. It never writes the key to the extension's folder,
the store, a log or a page.

The page sends the placeholder `Authorization: Bearer agenthail-key`. The
daemon swaps in the key, in the mount's `keyScheme`, only when the browser marks the request
`Sec-Fetch-Site: same-origin`, so another page cannot spend it. While a key is
named, the daemon reads it for every request to the mount (answering 502
`key_unreadable` when it cannot) and replaces it with `[redacted]` in each
answer's headers and body, streamed or not, whether or not that request
carried it, since an app may keep the key and show it later. It asks the app
for answers without content encoding then, and refuses one that comes encoded
anyway. Such a mount refuses upgraded connections, WebSockets included, with
`403 keyed_upgrade`, since their frames cannot be redacted. The `signin`
script is how the placeholder gets into the app: while a key is named, the
daemon adds `<script src="/_agenthail/signin.js">` to the app's HTML pages when
the dashboard frames them or the person opens them directly, and serves the
extension's script there. A mount with a `signin` script sends its HTML pages
with `Cache-Control: no-store` and without `ETag` or `Last-Modified`, and asks
the app for the whole page whenever it adds the script, so a copy the browser
kept from before the key was named cannot come back as a 304 without it. A script for an app that keeps its key in local
storage can be one line. It replaces any saved value that isn't the
placeholder, because Agenthail's web views keep each page's storage, so a key
saved there earlier would otherwise be sent forever:

```js
if (localStorage.getItem('apiKey') !== 'agenthail-key') localStorage.setItem('apiKey', 'agenthail-key');
```

The extension's server reaches the app with `ah.fetch`, and the daemon makes
the request. The path is joined to the mount's approved upstream, so an
absolute URL, a `//host` path or a `Host` header is refused, and so are
`Authorization`, `Cookie`, forwarding, `Accept-Encoding` and `Range` headers.
The daemon adds `Authorization: Bearer <key>`, or the key alone under
`keyScheme: "raw"`, when the mount has a key,
follows redirects only within the upstream, stops after 30 seconds and refuses
an answer over 8 MiB. It decodes gzip itself and refuses an answer in any
other content encoding, so the key is replaced with `[redacted]` wherever the
answer repeats it, and no error names it. The daemon logs each request by extension, mount, method and
path, without the query or headers. Requests to services that need no key can
use Node's own `fetch`.

## Capabilities and the extension sender

`ah.call` reaches the tools that need no session of the caller's own:
`agenthail_sessions`, `agenthail_read`, `agenthail_history`,
`agenthail_projects`, `agenthail_requests`, `agenthail_answer`,
`agenthail_send`, `agenthail_channel_send`, with `control.all`
`agenthail_limit_release`, and with `ledger` `agenthail_ledger_read` and
`agenthail_ledger_write`. Any other tool answers `not_for_extensions`.

An extension holds only the capabilities its manifest declares and the person
approved, with `agenthail extensions approve <id>` or the dashboard's Approve
button. Approval grants what the manifest declares at that moment; declaring
more later waits for a new approval. Until then the tools answer as for a
caller without those capabilities, usually `out_of_scope`.

| Capability | Grants |
|---|---|
| `read.all` | read every session on this host, and receive every daemon event |
| `control.all` | send to any session on this host |
| `requests.answer` | answer the approvals and questions it can read |
| `tools` | offer tools to agent sessions |
| `ledger` | read and write the ledgers of the projects the person grants it (below) |

### The ledger

An extension that holds `ledger` reaches no ledger until the person names the
projects, one by one:

```
agenthail extensions ledgers <id> +<project> -<project> ...
```

`approvals.json` keeps each grant as the project's ledger key, so renaming the
project keeps it. Approving the extension again keeps the grants while its
manifest still declares `ledger`. Run inside a session, the command raises an
ask of origin `extension-grant` naming the projects, as `approve` does.

The extension is in no project, so every ledger call names one in `project`; a
project not granted answers `capability_missing` with the command that grants
it. Reads take every view. Writes are recorded as `extension:<id>` and are
limited to what a tool outside the work records: `work` with `add`, `comment`,
`edit` (text, description and labels only), `block`, `unblock`,
`park`, `unpark`, `close` and `reopen`. Claiming, submitting, reviewing,
handing off, taking over, proofs, briefs, the running `log` and `asLead` belong to the session
that holds the item or to the person, and are refused.

`ah.on('ledger.changed', handler)` hears `{type: "ledger.changed", entityId:
<ledger key>, data: {projectKey, version}}` for the ledgers granted to the
extension, at most once a second per project, with or without `read.all`.
These events do not go through the daemon's event stream, so an extension
holding `read.all` hears no other extension's ledgers. Changes made while the
host is down are offered again, newest version per project, once it is back.

Messages and history name the extension as `extension:<id>`, labelled
`<label> (extension)`. It is never taken for the person. It reads no messages,
so a send to it is refused with a reason.

## Process and protocol

The daemon runs `runtime/node/bin/node extension-host/host.mjs --socket
~/.agenthail/extension-host.sock --version <daemon version> --store
~/.agenthail/extensions-data/store.db`, supervised like the
[browser host](browser-host.md): a fresh secret on stdin, a 0600 socket, the
`hello` check, restarts with backoff from 1 to 30 seconds, and a log at
`~/.agenthail/extensions-data/host/host.log`. `AGENTHAIL_EXTENSION_HOST`
overrides the script path. A Unix socket path holds at most 103 bytes on macOS
and 107 on Linux; with a home directory long enough to pass that, the host does
not start and its error says so.

| Method | Params | Result |
|---|---|---|
| `hello` | | `{protocol: 1, hostVersion, pid}` |
| `status` | | `{extensions: [{id, state, error, actions, jobs: [{name, everySeconds, source}], tools, events, lastEventError}]}` |
| `load` | `{extensions: [{id, dir, token, mcpURL}], writeTools}` | as `status` |
| `action` | `{id, name, input, caller}` | `{result}` |
| `job` | `{id, name}` | `{}`; for a source, after storing its value or error |
| `sources` | `{id, name?}` | `{sources}` or `{source}`, as a page's `/s` |
| `tool` | `{id, name, input, caller, token}` | `{result}` |
| `events` | `{events, to}` | `{}`, at once; handlers run after |

`load` replaces everything loaded: it calls each cleanup function, imports
every `server.ts` again and returns each extension's state, `loaded` or
`failed` with the error. One extension that fails does not stop the others.
The daemon runs one `load` at a time and delivers no events while one is in
flight. A `load` that fails or times out leaves the host's state unknown, so
the daemon restarts the host, and the new host's own `load` ends the wait.

Each load gives every extension a new random token. The host calls tools by
posting MCP `tools/call` to the daemon's loopback `/mcp` with that token as the
bearer, and the daemon maps the token to the extension and the capabilities it
holds now. A reload or host restart makes the previous tokens worthless.

The daemon keeps one cursor on the event hub for all extensions. When the host
is down it holds what it has not delivered (up to 1024 events) and retries
every second, so events published while the host restarts are delivered once
it is back.

## History and Undo

`~/.agenthail/extensions/` is a git repository the daemon owns, so whatever an
agent changes there can be shown and undone. Git runs with no user or system
configuration and no hooks. `node_modules/`, `.DS_Store` and `.lock` are
ignored.

- When a turn completes, everything changed in the folder since the last
  commit is committed under the session's name, with the trailers
  `Agenthail-Session` and `Agenthail-Turn`, plus one `Agenthail-Also-Running`
  per other session that was mid-turn then (`alsoRunning` in the history),
  since the change may hold their edits too. A turn that changed nothing makes
  no commit. Turn starts and ends are handled one at a time in the order they
  were observed.
- When a turn starts and no other session is mid-turn, anything changed since
  the last commit is committed as `person`, `Edited by hand`. While another
  turn runs those edits may be its own, so they wait for the next turn's
  commit instead.
- The first commit holds what the folder held when the daemon first saw it; a
  folder a turn created starts empty, so its files are that turn's.
- After a turn's commit, and after an undo, the daemon assigns mount ports,
  reloads the host and publishes `extension.changed` with `{"rev": "<rev>",
  "extensions": ["<id>", ...]}`, the extensions that change touched. The
  dashboard's Extensions tab then reads the list again, and
  reloads the page or mount it frames when its extension is among them and the
  folder's newest change moved. A page opened on its own reloads itself through
  `/_ah.js`, which the daemon serves with its event cursor at that moment, so
  the page hears only changes made after it loaded, and only its own; it
  reloads too when the stream reports it missed events.
- A change takes effect when it is committed; nothing asks the person to keep
  it or waits on them. Each extension's History on the Extensions tab lists
  the latest 30 changes that touched it with Show (the patch), Undo, and what
  the checks below found, so any one change can be undone on its own. Asks of
  origin `extension-change` that older versions raised are withdrawn once when
  the daemon starts.
- Undo reverts one commit as a new commit by `person`. A revert that meets a
  later change to the same lines is abandoned with `409 conflict` and the
  folder is left as it was. Edits not yet committed may belong to a turn still
  running, so undo never commits or discards them: undoing a commit whose
  files have such edits is refused with `409 conflict` until a turn records
  them. Undoing the commit that created an extension is
  refused the same way while a later commit touched that extension. Otherwise
  the extension's folder is removed, its approval and key references are
  forgotten, its mounts give up their ports, and the tables it made in the
  store (those named with its `ah.table` prefix) are dropped. A table whose
  name another remaining extension's prefix also matches is kept.

## Extensions Agenthail ships

`agenthail extensions install <id>` copies an extension that ships with
Agenthail from `extensions/<id>` in this repository, without its tests, into
`~/.agenthail/extensions/<id>`, recorded in the history as `agenthail`'s
change. Running it again writes back the shipped copy of any file that differs
and leaves other files in the folder alone; nothing changes when none differ.
An installed extension holds nothing until the person approves it, so a
session may install one. `linear` is shipped this way
([extensions/linear](../../extensions/linear/README.md)).

## Building with an agent

`agenthail extensions build "<what it should do>" [--agent claude|codex]`, or
New extension on the dashboard's Extensions tab, starts an ordinary session as
the person: Claude unless Codex is named, with `~/.agenthail/extensions` as its
working directory and the surface's own permission mode, so it asks only what
the person's other sessions ask. Its first message is "Build or change an
Agenthail extension in this folder. Read AGENTS.md first." followed by the
person's text. The person keeps talking to it to iterate, and each of its turns
is a change in the history that the person can undo. Run from inside a session, `build` names that session (`sessionId`) and its role's `extension-build` decides it ([mcp.md](mcp.md#agent-roles)): by default the builder starts, still in the person's own mode, and the person is told.

The daemon writes `AGENTS.md`, `CLAUDE.md` (`@AGENTS.md`) and `recipes/*.md`
into the folder from copies built into the binary, when the daemon starts with
the folder present and before a build starts. A file is written when it is
missing or when the built-in copy differs from the one last written (recorded
in `~/.agenthail/extensions-data/seeded.json`), so the person's own edit lasts
until a newer Agenthail changes that file. Each write is committed as
`agenthail`. `recipes` is not a valid extension id, and neither is `ledger`, the
Work page the daemon builds in (see [the ledger docs](../ledger.md#the-work-page)).

### Verified from what ran

`agenthail extensions call <id> <action> [--input <json>]` runs an action and
`agenthail extensions run <id> <job>` runs a job once, never while the same job
is running. Both first reload the extensions if the folder's files differ from
what the host loaded, so they run what is on disk. Inside a session they run as
that session.

Each run is recorded in `~/.agenthail/extensions-data/calls.json`, the newest
20 per extension: action or job, ok or the error, time, who ran it and the git
tree hash of the extension's folder that was loaded (hashed through a scratch
index, so nothing is staged). A change's `checks` in the history say `<id> verified: <name> ran
ok at 23:01 against this version` only when a successful run's hash equals the
folder's tree in the change's commit, and `<id> not verified` otherwise. A
run is recorded without a hash, and so checks nothing, when the folder changed
while the host loaded it or the extensions reloaded while it ran. A
successful run updates those checks at once.

### Approval stays the person's

`approve`, `key` and `ledgers` run inside a session are refused with `403
ask_the_person`, and raise an ask of origin `extension-grant` to the person,
pushed to their devices: `Approve` or `Decline`, with what would be granted, or
which key place and upstream. The same request while its ask is open raises no
second ask. Approving applies exactly what the ask showed: if
`extension.json` or the mount's upstream changed since, the answer is refused
with `409` and nothing is granted. Only the person answers; every session, including one that may act for the person elsewhere, is refused with `403 forbidden`. A key place too
long to show in an ask is refused outright; the person names it from their own
shell. Pending requests are kept in `~/.agenthail/extensions-data/grants.json`.
This keeps an agent from approving by habit; it is not a wall, since an agent
in bypass mode on the same account can reach what the CLI uses.

## Commands

```
agenthail extensions [list] [--json]   each extension's state, page, capabilities, jobs and last errors
agenthail extensions build "<text>" [--agent claude|codex]  start a session that builds or changes extensions
agenthail extensions call <id> <action> [--input <json>]  run an action against the folder as it is now
agenthail extensions run <id> <job>    run a job once now
agenthail extensions install <id>      copy an extension Agenthail ships into the folder
agenthail extensions approve <id>      grant the capabilities extension.json declares
agenthail extensions ledgers <id> +<project> -<project> ...  choose the projects whose ledger it reaches
agenthail extensions reload            read the folder again and reload every extension
agenthail extensions key <id> <mount> ...  name where a mount's key is kept, or --clear it
agenthail extensions history [<id>]    the folder's changes, or one extension's, newest first, with who made each
agenthail extensions undo <rev>        undo one change
```

`GET /api/v1/extensions` returns the same list, each mount with its port,
state, whether it is on the tailnet and where its key is kept (`read` scope).
Clients show the words the daemon gives, so every app names things the same
way: each extension's `name` (its label, else its id), `stateText` (`Running`,
`Has a problem` when it runs with an error in it, its page, a mount, a job or
an event handler, `Starting`, `Failed`, `Can't load`, `Not running`,
and `Unknown` for a state it doesn't know),
`capabilityWords` and `pendingCapabilityWords` (each capability in plain words,
in the order of `capabilities` and `pendingCapabilities`), and each mount's
`displayName` and `stateText` (`Running`, `Waits for your OK`, `Failed`). The
words come from `extension.StateWords`, `extension.MountStateWords`,
`extension.CapabilityWords` and `Mount.MountName`.
`POST /api/v1/extensions` with `{"action": "reload"}`, `{"action": "approve",
"id": "<id>"}`, `{"action": "key", "id": "<id>", "mount": "<mount>", "key":
{"file": "<path>"}}` (or `env`, `keychain`, `command`, or `null` to forget it)
`{"action": "ledgers", "id": "<id>", "add": ["<project>"], "remove":
["<project>"]}` or `{"action": "install", "id": "<id>"}` changes it
(`settings` scope). Each extension in the list
carries the ledger keys it was granted under `ledgers`. `POST /api/v1/extensions/history/<rev>/undo`
undoes a change (`control` scope, so a paired device can roll one back) and
answers `{undone, removed}`. `POST /api/v1/extensions/build` with `{"message": "<text>", "surface":
"claude"}` starts the builder (`control` scope) and answers as `session-create`.
With `?host=<paired host>` the request, including its idempotency key, goes to
that host, which starts the builder in its own extensions folder with its own
agent, and the answer's session id comes back qualified (`host::id`). A host
that refuses, because its extensions are off or its agent is missing, answers
for itself; nothing builds here instead.
`POST /api/v1/extensions/<id>/call` with `{"action": "<name>", "input": {...}}`
or `{"job": "<name>"}` runs it (`control` scope) and answers `{result, ran,
tree, reloaded}`; `"sessionId"` runs it as that session, accepted only from
this machine. `approve`, `key` and `ledgers` with `"sessionId"` raise the person's ask
instead. `GET /api/v1/extensions/history/<rev>` returns the change and its
`patch`, cut at 256 KiB with `truncated` set.
`GET /api/v1/extensions/history?limit=50` lists the changes (`read` scope),
each with `rev`, `author`, `time`, `message`, `title` (who made it and what it
did, as the dashboard and CLI show it), `sessionId`, `turnId` and, per
extension, `created`, `removed` and the files `added`, `updated` and
`deleted`, `checks` (the lines above about whether a run verified it), and
`root` for the first commit, which can't be undone and has no checks. With `&id=<id>` it lists
only the changes that touched that extension, each still with every file it
changed, since undo reverts all of them.
