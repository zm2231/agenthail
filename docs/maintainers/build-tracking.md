# Rust build tracking

Cargo never deletes the output of a build that a newer build replaced. A
shared target folder keeps every old `deps/` artifact, every example binary
and every temporary object an interrupted build left, and grows without bound:
one reached 275 GB, most of it from build hashes no current build used.
Agenthail records each Rust compilation its agents run, so a tool can tell
which build hashes a newer build replaced, instead of guessing from file ages.
Nothing here deletes anything; the `disk` extension reads the records and
offers removal for the person to apply.

## How a build gets recorded

When the daemon starts, it points `~/.agenthail/bin/agenthail-rustc-wrapper` at
its own binary. Every agent Agenthail starts (Claude, Codex, ACP agents and
tmux launches, through `surface.AgentEnv` and `surface.AgentEnvArgv`) gets
`RUSTC_WRAPPER` set to that link, once the link resolves.

Cargo runs `$RUSTC_WRAPPER <rustc> <args...>` for every unit it compiles, and
for the compiler probes some build scripts make. The agenthail binary, started
under the wrapper's name, appends one JSON line for a compiled unit and then
execs the compiler, so cargo's jobserver descriptors, stdio and exit status
pass through unchanged. A record that cannot be written never stops the
build. A unit cargo finds fresh is not compiled, so a no-op build records
nothing.

A wrapper the agent's environment already names in `RUSTC_WRAPPER`, or that
the cargo home's `config` or `config.toml` names in `build.rustc-wrapper`
when the environment does not, still runs: it is passed on in
`AGENTHAIL_RUSTC_WRAPPER_NEXT`, and the wrapper execs it in place of the
compiler. Cargo prefers the variable to its config, so without this a wrapper
such as sccache would stop running. A project's own `.cargo/config.toml`
wrapper is read by cargo only when it builds there, so it is not seen and is
bypassed for agents. `RUSTC_WRAPPER=` set empty turns any configured wrapper
off, as it does for cargo.

Builds the person runs in their own shell are not recorded unless they set
`RUSTC_WRAPPER` to the link themselves.

Measured on a 32-core Linux build host with a 371-unit workspace, the wrapper
costs about 15 ms of CPU per compiled unit, about 1% of a clean build's CPU,
and setting it does not change cargo's fingerprints: a target folder built
without it stays fresh when built again with it.

## Records

`~/.agenthail/rust-builds/<UTC date>.jsonl`, one line per compiled unit,
appended with `O_APPEND`:

| Field | Meaning |
|---|---|
| `at` | Unix milliseconds when the unit started compiling |
| `session`, `surface` | The agent session, from `AGENTHAIL_SESSION_ID` (`agenthail`), `CLAUDE_CODE_SESSION_ID` (`claude`) or `CODEX_THREAD_ID` (`codex`), when set |
| `crate` | `--crate-name` |
| `crateTypes`, `test` | `--crate-type` values and whether `--test` was passed |
| `features` | the `feature="..."` values of `--cfg` |
| `metadata`, `hash` | `-C metadata` and `-C extra-filename` without its leading dash: the hash in the unit's file names |
| `outDir` | `--out-dir`: `<target>/[<triple>/]<profile>/deps`, `.../examples` or `.../build/<package>-<hash>`; with cargo's newer build-dir layout, `.../build/<package>/<hash>/out` for every unit |
| `incremental` | `-C incremental` |
| `target` | `--target` |
| `source` | the crate root, as passed (relative to `cwd`) |
| `package`, `version`, `manifestDir` | `CARGO_PKG_NAME`, `CARGO_PKG_VERSION`, `CARGO_MANIFEST_DIR` |
| `rustc`, `cwd` | the compiler cargo named and the working folder |
| `cargoPid` | the wrapper's parent process: the cargo run that asked for the unit |

A probe, such as `rustc -vV`, names no crate or output folder and is not
recorded. Readers own the files once written: the `disk` extension reads them
from the offset it reached and deletes a day's file 14 days after it has read
all of it.
