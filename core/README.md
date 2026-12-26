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
- Only a whole read of a chat closes a request it leaves out, and a read never undoes anything newer than its start.
- An answer that may have arrived stays marked `unsure`. The answer itself is never stored.

Not there yet: following a chat whose id changes, parked turns, permission modes, and a connection for the app.
