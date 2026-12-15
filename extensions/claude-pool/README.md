# Claude account pool

An Agenthail extension that links to a Claude account proxy
([CLIProxyAPI](https://github.com/router-for-me/CLIProxyAPI)) you already run.
The proxy holds the accounts and picks one with room for each request, so a
session keeps working when one account reaches its usage limit. The proxy is
deployed and updated on its own; the extension never starts, stops or
configures it.

The extension:

- shows the proxy's address, whether it answers, the version it reports and
  how many Claude accounts it holds and how many are full;
- signs a Claude account into the proxy from the Mac app's Usage panel, or
  from a paste field on its page;
- mounts the proxy's console, where you remove and turn off accounts;
- notices when an account that was full has room again, because its limit
  reset early or it was signed in again, and lets the sessions a usage limit
  stopped behind the proxy continue at once instead of waiting for the reset;
- turns the Claude pool on or off: while on, every Claude session Agenthail
  starts on any paired computer runs through this proxy from its next start,
  in its own config folder, and still takes the account you pick for it
  ([the Claude pool](../../docs/maintainers/proxies.md#the-claude-pool)).

It reads the proxy's accounts every 15 seconds and changes the proxy only to
sign in an account you add. Each account's usage, which
account served a session, and Prefer are in Agenthail's Usage panel, from the
proxy configured in [account proxies](../../docs/maintainers/proxies.md).

## Install

1. Configure the proxy in Agenthail, by an address your other computers can
   reach, as [account proxies](../../docs/maintainers/proxies.md) describes.
   With the pool on, no Claude root needs to point at it:

   ```
   agenthail proxies add pool http://pool-host:8317 --key-file ~/.config/agenthail/pool-proxy.key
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

The page says the proxy refused the key until step 4 names the right one.

The extension needs `control.all` to let stopped sessions continue. A
usage-limit stop is kept by the machine that runs the session, so this lets go
the stops of sessions on the machine the extension runs on; install it on each
machine whose sessions use the pool to cover theirs.

The console link opens the mount on this machine. Viewed through a paired
host, the page asks you to open Account proxy from the Extensions list
instead, since the mount has a port of its own there.

## Adding an account

On the Mac, open Usage and press Add account. The app opens the Claude
sign-in page in your default browser and catches the page it returns to on
`http://localhost:54545/callback`, then hands that address to this extension,
which passes it to the proxy. The new account starts out not preferred.

If port 54545 is in use on the Mac, or you sign in from another device, open
this extension's page, press Start sign-in, sign in, and paste the address the
browser ends on. That page doesn't load; its address carries the sign-in code.

## Tests

```
node --test extensions/claude-pool/test/*.test.ts
```
