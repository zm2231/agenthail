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

## Storage and routes

Views live in `~/.agenthail/views/<hex session id>/<name>.html` and
`<name>.json` (title, height, version, bytes, updated). A session keeps its 64
most recently shown views.

| Route | What it does |
|---|---|
| `GET /api/v1/session-view?sessionId=` | The session's views, newest first |
| `GET /api/v1/session-view?sessionId=&name=` | The page, sent with `Content-Security-Policy: sandbox allow-scripts`, its title, version and height in `X-Agenthail-View-*` headers |
| `POST /api/v1/session-view/call?sessionId=&name=` | A data call from the page (below) |

Both are host-routed by `sessionId`, so a session on a paired computer is
served by the daemon that runs it.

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
