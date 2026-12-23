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
