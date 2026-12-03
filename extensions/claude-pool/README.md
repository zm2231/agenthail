# Claude account pool

An Agenthail extension for Claude accounts shared through an account proxy
([CLIProxyAPI](https://github.com/router-for-me/CLIProxyAPI)). One machine holds
the accounts and runs the proxy; every machine that wants the pool points a
Claude config root at it. The proxy picks an account with room for each
request, so a session keeps working when one account reaches its usage limit.

The extension:

- mounts the proxy's console, where you add and remove accounts once for every
  machine;
- shows each account's state and usage windows, and requests per model;
- notices when an account that was full has room again, because its limit
  reset early or it was signed in again, and lets the sessions a usage limit
  stopped behind the proxy continue at once instead of waiting for the reset.

It reads the proxy's accounts every 15 seconds and never changes the proxy.

## Install

On the machine that runs the proxy:

1. Configure the proxy in Agenthail and point a Claude root at it, as
   [account proxies](../../docs/maintainers/proxies.md) describes:

   ```
   agenthail proxies add pool http://127.0.0.1:8317 --key-file ~/.config/agenthail/pool-proxy.key
   ```

2. Copy this folder into your extensions:

   ```
   cp -R extensions/claude-pool ~/.agenthail/extensions/claude-pool
   ```

3. In `~/.agenthail/extensions/claude-pool/extension.json`, set the `proxy`
   mount's `upstream` to the proxy's address. In `pool.json`, set `proxy` to
   the name you gave the proxy in step 1.

4. Approve it and give the mount the proxy's management key:

   ```
   agenthail extensions approve claude-pool
   agenthail extensions key claude-pool proxy --key-file ~/.config/agenthail/pool-proxy.key
   ```

The extension needs `control.all` to let stopped sessions continue. A usage-limit stop is kept by
the machine that runs the session, so this lets go the stops of sessions on
the machine the extension runs on; install it on each machine whose sessions
use the pool to cover theirs.

## Tests

```
node --test extensions/claude-pool/test/*.test.ts
```
