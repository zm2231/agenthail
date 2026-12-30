# Agenthail core

The start of Agenthail rebuilt on plugins. The kernel (`src/kernel.ts`) starts a host and loads plugin folders; it knows no feature and no agent. Runs on Bun.

```sh
cd core
bun install
bun test
bun start   # prints your live sessions, read from the Agenthail you run now
```

- `src/api/`: all a plugin may import (`@agenthail/api`). Chord stays behind it.
- `plugins/sessions/`: the session list, made of what agent plugins contribute.
- `plugins/needs-you/`: every session waiting on a person.
- `plugins/agenthail-today/`: reads `agenthail list --json`. It can't change a session.

## Questions and permissions

`plugins/requests` holds what every agent asks a person. A plugin adds an agent by contributing a `RequestHandler` and
reporting what its agent asks; each `Request` lists what it can be answered with, so nothing checks which agent it is.

- Every change has a number (`seq`). A reader asks for `changes(after)` and gets what it missed, or everything.
- Only a whole read closes a request it leaves out, and a read never undoes anything newer than its start.
- An answer that may have arrived stays marked `unsure`. The answer itself is never stored, and a closed card
  drops what was asked (the database may keep the old text until it next tidies its file).
- Once this is installed anywhere, changing a stored shape needs a new `version` and a `migrate`.

- Each paired computer is read at its own pace, and one that can't be read says so. A chat that moves keeps its cards.

Not there yet: work waiting for review, and permission modes.

## The door

`plugins/door` is one HTTP server, on this computer only, for the routes plugins contribute (`Routes`). While it runs,
`~/.agenthail/core/door.json` holds its address and token, readable by you alone.

- `GET /requests?book=&after=&sources=` answers as soon as there is something newer than the caller has, or after 25 s.
- `POST /requests/answer` takes `{ key, answer }` and says what became of it: `taken`, `refused`, `gone` or `unsure`.

## With the app

The Mac app runs `~/.agenthail/core/start` for as long as it is open, if there is one. While the core has a question, the
app's answer to it goes through the core; otherwise straight to the service. An answer for a chat whose terminal you
picked always goes straight there. A phone, or an app pointed at another computer, doesn't use this core.

## Plugins, places and parts

A plugin is a folder with a `plugin.json` and a `server.ts`:

- `~/.agenthail/plugins/<name>/` counts everywhere.
- `<project>/.agenthail/plugins/<name>/` counts in that project alone. Its code isn't run until you allow it.

Places go everywhere → project → chat. A setting or an on/off switch applies where it's set and below; the nearest wins.

A **part** is a named piece of a feature that others may change. A change gets the part as it is and returns it as it
should be, so adding, adjusting and replacing are the same thing:

```ts
import { plugin } from "@agenthail/api";
const Steps = plugin("agenthail.ledger").part<readonly string[]>("steps");
export default plugin("acme.qa").server((ah) => ah.change(Steps, (steps) => [...steps, "Ready for QA"]));
```

Changes apply widest place first, then by plugin name. One that throws, returns nothing or fails the part's own check is
left out and told of; the part stays as it was. Edits are taken up as they're saved.
`GET /plugins`, `POST /plugins/switch` and `POST /plugins/allow` list and control them.
