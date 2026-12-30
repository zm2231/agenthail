# Extension host

One supervised Node process beside the background service. It runs extensions (`docs/maintainers/extensions.md`) and
plugins, which change named parts of Agenthail.

- `core/api/`: all a plugin may import (`@agenthail/api`). Chord stays behind it.
- `core/kernel.ts`: loads plugin folders, and takes up edits within a few seconds. It knows no feature.
- `core/run.ts`: what the service asks of it.
- `plugins/`: the built-in ones. All but `parts` are off until the app's lists come from here (`NOT_YET` in `core/run.ts`).

`npm test` runs the tests, `npm run check` the types. Nothing here may be native code: one tree ships to every platform.

## Plugins, places and parts

A plugin is a folder with a `plugin.json` and a `server.ts`:

- `~/.agenthail/plugins/<name>/` counts everywhere.
- `<project>/.agenthail/plugins/<name>/` counts in that project alone. Its code isn't run until you allow it.

Places go everywhere → project → chat. A setting or an on/off switch applies where it's set and below; the nearest wins.

A **part** is a named piece of a feature that others may change. A change gets the part as it is and returns it as it
should be, so adding, adjusting and replacing are the same thing:

```ts
import { LedgerSteps, plugin } from "@agenthail/api";
export default plugin("acme.qa").server((ah) =>
	ah.change(LedgerSteps, (steps) => steps.toSpliced(4, 0, { id: "qa", label: "Ready for QA", phase: "verify", tag: "qa" })),
);
```

Changes apply widest place first, then by plugin name. One that throws, returns nothing or fails the part's own check is
left out and told of; the part stays as it was. Edits are taken up as they're saved.
`agenthail plugins` lists them, allows a project's, and turns any on or off, everywhere or in one project.

Extensions run in the same process and change parts the same way, with `ah.change('agenthail.ledger.steps', make)`.
The parts there are so far are in `core/api`: `LedgerSteps`, the steps a project's work goes through.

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
