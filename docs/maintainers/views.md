# Views

A view is a page an agent shows the person inside its conversation: a chart,
a diagram, a table, a mockup, or a live board that reads Agenthail's data. The
agent calls `agenthail_view`; the page appears where that call sits in the
transcript, and the person can open it in the session panel or pin it there as
a tab.

## The tool

`agenthail_view` takes `name`, `title`, and either `html` (a document or a
fragment) or `path` (an absolute `.html` path inside the session's folders,
checked like the browser tool's screenshot path, and opened through
`os.OpenRoot` with no link followed), plus an optional `height`.

- A name is 1 to 64 lowercase letters, digits or dashes. Showing the same name
  again replaces the page and counts its version up; earlier rows of that name
  in the transcript become a one-line pointer to the newest.
- A page is at most 2 MiB. A page that sizes anything by the viewport's height
  (`vh`, `svh`, `lvh`, `dvh`) is refused: the frame grows to fit its page, so
  such a size grows the frame again and again.
- The tool is deferred (not always loaded). Its description carries the theme
  variables and the data calls, so an agent needs nothing else to use it.

The result is `{"agenthailView": {"name", "title", "height", "version"}, "then"}`.
That marker survives the Claude and Codex transcripts, which keep tool results
only as text, and the daemon turns it into `item.view` on the tool result
(`surface.PresentTimelineItem`), the way `agenthail_send` calls get
`item.agent`. Clients never parse the result themselves.

## Codex visualizations

Codex's visualize skill writes a page to a file and puts a line
`visualize{"path":"<absolute path>.html"}` (with an optional `title` and
`mode`) on its own in its final message. When the daemon presents an assistant
message (`journalItemReader` and the provider history page), it takes each such
line outside a code fence (`surface.VisualizeDirectives`; a clipped message is
left as it is, since its shown text must stay the start of its full body), shows the file as a
view named after it and its path (`views.NameFor`: the file's name and twelve
hex characters of its path's hash; a name another file already holds is
refused),
and lists the views on the item as `item.views`. The message's `shown` text
leaves the lines out; its `text` keeps them, so an agent reading the transcript
still sees what was shown. The Mac app draws the views after the shown text.

- The file must be inside `$CODEX_HOME/visualizations` or the session's
  folders, opened as `agenthail_view` opens a path (`openInFolders`). One that
  isn't, or that fails the page checks, adds a line to the shown text saying it
  couldn't be shown. A file that no longer exists shows the view's kept copy
  of it, if it has one (as when Codex has since removed the file).
- The file is read each time the message is presented and compared with the
  stored page (`Store.Import`); only different content or a new title makes a
  new version.
- Codex's page globals map onto the bridge: `window.openai.widgetState` and
  `setWidgetState` are the view's state, `sendFollowUpMessage({prompt})` is a
  follow-up, `openExternal({href})` opens a link. Its theme variables
  (`--background`, `--foreground`, `--muted-foreground`, `--border`,
  `--viz-series-1` to `-6` and the rest) are set from the `--ah-*` ones. Its
  base classes (`.card`, `.btn`) are not provided.

## Storage and routes

Views live in `~/.agenthail/views/<hex session id>/<name>.html` and
`<name>.json` (title, height, version, bytes, updated, and for an imported file
its path, size and modification time), with what the page saved in
`<name>.state.json`. A session keeps its 64 most recently shown views. Pruning one leaves `<name>.gone` with its last
version, so the name shown again counts on from there and an app still holding
the old page takes the new one, and keeps its saved state. Files imported from
visualize lines neither prune nor count toward the 64, so reading a long
history removes nothing; the file is opened and read under the store's lock,
so two reads at once can't store an older copy as the newer version.

| Route | What it does |
|---|---|
| `GET /api/v1/session-view?sessionId=` | The session's views, newest first |
| `GET /api/v1/session-view?sessionId=&name=` | The page, sent with `Content-Security-Policy: sandbox allow-scripts`, its title, version and height in `X-Agenthail-View-*` headers |
| `GET /api/v1/session-view?sessionId=&name=&version=` | That version of the page: the current one, or one kept by a pin; `view_version_gone` (404) otherwise |
| `POST /api/v1/session-view/call?sessionId=&name=` | A data call from the page (below) |
| `POST /api/v1/session-view/pin?sessionId=` | Pin `{name, version?, holder}` (the current version when none is given) or unpin `{name, version, holder, unpin: true}`; needs `control` |

Both are host-routed by `sessionId`, so a session on a paired computer is
served by the daemon that runs it.

## Pinned versions and live pages

Showing a name again replaces its page, so a decision that rests on a view
pins the version it saw. A pin keeps that version as its own copy,
`<name>.v<N>.html` and `.json`, with the holders that pin it in
`<name>.pins.json`. Later versions and pruning leave the copy alone; it goes
when its last holder unpins it. The pin route is host-routed like the others,
so the session's own daemon keeps the copy; a decision that must outlive the
session or its host copies the pinned version where it needs it.

A view is `live` from the first `read` or `source` call its page makes, since
it then shows data as it is now rather than as it was when shown. The app sends
the version of the page making the call (`&version=` on the call route), so an
older open or pinned page marks its own version, not the newest. A new version
starts not live. A page's calls work while its view has a current page or any
pinned version, so a pinned page keeps reading and saving after pruning, and
pinning a version already kept never rewrites the copy. The page route answers it as `X-Agenthail-View-Live`, the
list as `live`, and a pinned copy keeps the flag of its version.

## Data: what a page can read

A page has no Agenthail credential and no network path to the daemon. It asks
the app that shows it, over the web view's message channel, and the app makes
the call with its own credential:

- `agenthail.read(tool, args)` runs one of `agenthail_whoami`,
  `agenthail_sessions`, `agenthail_read`, `agenthail_history`,
  `agenthail_projects`, `agenthail_requests` or `agenthail_ledger_read` as
  the view's session: the same role, reach and limits that session has, through
  the same checks as an MCP call (`callMCPTool`). Write tools are refused with
  `not_for_views`.
- `agenthail.source(extension, name)` reads an extension source its server
  shares with views (`ah.source({name, views: true, ...})`), the same answer
  as the extension page's `GET /s?name=<name>`. Any other source, and any
  extension the daemon doesn't have, is refused with `not_shared_with_views`;
  an extension that is loading or failed answers `unavailable` (503), so a
  page can try again. The extension host checks the flag in the same
  step that reads the value, so a reload that stops sharing a source takes
  effect on the next read. Sharing is the extension's choice because a view
  runs any session's page: anything shared is readable by every view.
- `agenthail.open(url)` opens an http(s) link in the browser.

## What a page keeps and sends back

- `agenthail.state` is what the page last saved, or `null`;
  `agenthail.setState(value)` saves any JSON up to 16 KiB (`null` clears it).
  It is kept per view and session (`op: "state"` and `op: "setState"` on the
  call route), so it is there when the page loads again, in the transcript or
  a tab, and after the app restarts. The app reads it with the page and puts it
  in the document as `<script type="application/json" id="agenthail-state">`.
  Every save gets a revision (`{"saved":true,"rev":n}`; `op: "state"` answers
  `{"state","rev"}`), later than any before it for that view. A view with no
saved state answers the time it was last written as its revision, so a view
pruned and shown again starts after every state the old one had. The app sends one
  view's saves one at a time, from any of its copies; a newer save replaces a
  waiting one, and every call it replaced gets the newer save's answer. The
  queue outlives a copy being closed. A save is optimistic in the page that made
  it; other open copies pick it up when they load again. A page loads with the
  newest stored state the app knows of, from its own fetch or a save.
- `agenthail.followUp(text)` puts a prompt in the person's composer for the
  view's session, ahead of anything they had typed, up to 8,000 characters. The
  person sends it, so a page never speaks for them.

The daemon refuses a call for a view the session does not have.

## Showing a page (Mac app)

`bake/app/src/views.rs` keeps one WKWebView per shown view and place
(inline in the transcript, or a panel tab). The six newest views of each
session whose transcript is on screen are live inline; an older one is a row with Open in panel. Each
window's panel adds its open view tab. At most 16 web views exist; one no
longer wanted is dropped first.

Each load of a page gets a new generation, written into the document as
`<meta name="agenthail-generation">`. The bridge stamps every message with it,
and the app drops a message or a call's reply from an earlier generation, so a
page reloaded with a newer version never gets an answer meant for the old one.

- The page is loaded with `with_html`, so it has no origin of its own. The app
  wraps it with a Content-Security-Policy (inline and https scripts and
  styles, https and data images and fonts, https fetches; no frames, forms or
  base) and a theme sheet of `--ah-*` variables built from the current paint
  (`views::style`). A theme change re-sends the sheet into the open page.
- An init script (`feed::views::BRIDGE`) defines `window.agenthail`, reports
  the height of the page's content box (the root element's box, never the
  viewport) through a ResizeObserver, and sends link clicks out. The
  navigation handler refuses any load but `about:`, `data:` and `blob:`.
- The frame's height is the page's reported height, or the height the agent
  gave until the page reports, clamped to 80 to 20,000 points. The transcript
  is virtualised (`virtual_rows`), which keeps each row's measured height by
  key, so a frame that grows re-measures its row in place.
- Frames are placed with `native_view_under`: the web view sits under Rune's
  canvas, so sheets, menus and popovers draw over it instead of being hidden.
  Extension pages use the same placement, which is why the app no longer
  removes a page while an overlay is open.

## The session panel

The right panel of a session is tabs (`bake/app/src/ui/panel.rs`). `KINDS`
lists the kinds of tab; each kind says which tabs it has for a session, draws
a tab's body and closes it. Adding a kind of tab is one entry there.

| Tab | Body |
|---|---|
| Overview | The session's sections (`ui::rail::rail`) |
| Changes | The conversation's diffs, moved here from above the transcript |
| Views | Every view in the conversation, with Pin |
| `view:<name>` | One view, full height; pinned per session, or open while selected |
| `ext:<id>` | An extension page, added from its page's toolbar; kept with the layout (`panelExtensions`) |

A panel extension page has its own web manager (`over::extensions` drives
`panel_web` beside `web`), so a page can show in the panel while another fills
the window.

## Drawing in Markdown

Rune draws fenced blocks through renderers registered by language
(`rune_kit::markdown::install_fence`, or `Markdown::fence_renderer` for one
document). The app turns on rune-kit's `mermaid` feature, so ` ```mermaid `
blocks in any message draw as native diagrams, from their complete lines while
the fence is still open.
Another kind of drawing is one more registered renderer.
