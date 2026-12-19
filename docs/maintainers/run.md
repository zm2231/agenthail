# agenthail run: servers, compose projects and builds agents start

Agents start dev servers, compose projects and long builds through Agenthail instead of in the background of their own shell. Starting one through Agenthail records it, and Agenthail stops everything a session started when that session's work settles. A process the person started is never stopped: only recorded launches are.

## Commands

```
agenthail run [--name web] [--until settled|turn] [--wait] [--output <dir>]... -- <command> [args...]
agenthail run [--name db] [--until settled|turn] compose [-f <file>]... [--profile p] [--env-file f] [--project-directory d] up [<up flags>]
agenthail run stop <name>
agenthail run list [--json]
```

The MCP tool `agenthail_run` takes `action` (`start`, `stop`, `list`), `command` (argv, run without a shell) or `compose` (the arguments after `compose`, ending with `up` and its flags), `name`, `until` and `cwd`. Both go through `agentRun` (`internal/daemon/run_launch.go`): the CLI sends the scope action `run` to `POST /api/v1/scope` with the calling session's id, the same path `agenthail thread create` takes, so the CLI and the tool get the same caller, the same ceiling and the same refusals. `run` works only from an agent session's shell, because a launch needs a session whose work settles. The start card teaches one line: start servers, compose and long builds with `agenthail run -- <cmd>`, use `$PORT`, and they stop when your work settles.

`--wait` copies the launch's log to stdout until the launch ends and exits with its exit code (128 plus the signal for a launch killed by one). Stopping the waiting command leaves the launch running. `--output` records a folder the build writes, for the disk extension.

## Who may launch, and where

A launch runs outside the session's sandbox and permission prompts, so a session whose ceiling is below `auto` (`plan`, `ask`, `edits`; a Codex session at `untrusted` or `on-request`) is refused with `exceeds_ceiling`. A session the person started outside Agenthail has no ceiling and may launch. The launch runs in the CLI's working folder (for the tool, `cwd` or the session's folder), which must be inside the ceiling's roots when it has any. A launch started inside the session's active worktree records that worktree's path.

## Starting

The daemon spawns the command with `Setsid`, so it has its own session and process group, stdin from `/dev/null`, and stdout and stderr appended to `~/.agenthail/launches/<id>.log`. The CLI sends its environment, so the launch has the agent's `PATH` and toolchains; the tool uses the daemon's. The program is looked up on that `PATH`, not the daemon's. The launch gets:

| Variable | Value |
|---|---|
| `PORT`, `AGENTHAIL_PORT_<NAME>` | a free port for this launch |
| `AGENTHAIL_PORT_<OTHER>` | the ports of the session's other running launches, so a front end finds its API |
| `AGENTHAIL_SESSION_ID` | the session |
| `AGENTHAIL_LAUNCH_KEY` | the launch's marker: a random secret, inherited by everything it starts, kept in the registry and never shown, so no process the launch did not start carries it |
| `RUSTC_WRAPPER` | the build-tracking wrapper ([build-tracking.md](build-tracking.md)) |

Ports come from 24000 to 24999, below the ephemeral ports Linux (from 32768) and macOS (from 49152) give outgoing connections. A port is given only when no running or kept launch on this host holds it and nothing listens on it, under one lock, so two worktrees never get the same one. A name is unique among a session's running launches; starting one whose name is taken is refused, and an ended launch of that name is dropped.

Every 5 seconds the daemon reads each running launch's processes and the TCP ports they listen on (`listening` on the row).

## Compose

`agenthail run compose ... up` needs Docker Compose 2.24 or newer, for the `!override` and `!reset` tags; an older one is refused with the version found. The project is named `ah-<first 8 of the session id>-<name>`, so each session and worktree has its own containers, networks and volumes; `-p` is refused. Compose's own file search turns off once a file is named, so the daemon finds the files as compose does (`COMPOSE_FILE`, else `compose.yaml`, `compose.yml`, `docker-compose.yaml` or `docker-compose.yml` with its override file, in the project folder or above) and names them all. It reads the resolved project with `docker compose config --format json`, gives each published port a free host port, and writes `~/.agenthail/launches/<id>.compose.yml`, which replaces each service's `ports` with `!override` (keeping each port's host address and protocol) and drops a fixed `container_name` with `!reset`, which two projects could not share. A published port range is refused. The launch runs `docker compose <files> -f <override> -p <project> up <flags>` in its own process group. `AGENTHAIL_PORT_<SERVICE>_<TARGET>` names each published port, and `PORT` the first.

A compose launch stays `running` until a stop runs, even after `docker compose up` exits (as with `up -d`), so its project is always taken down.

## Stopping

A launch's processes are read from one snapshot of the process table, with the marker of each of this user's processes: its process group, while the leader has the recorded start time or, once the leader has exited, while a member carries the marker (a group keeps its id while any member lives, so one verified member stands for the group), and every process outside the group that carries the marker, such as a server that daemonized with `setsid`. A pid reused by another process is never signalled. The same set decides whether a launch still runs and what a stop signals, so a launch whose only process daemonized stays `running` until it is stopped.

The marker keeps a stop to what the launch started, against an id a process happened to inherit or a guess. It is not a defense against a process of the same user that reads a launch's environment and copies its marker on purpose: such a process can already signal the launch's processes itself.

A stop sends SIGTERM to those processes, waits 10 seconds, then sends SIGKILL and waits 3 more. For compose, the stop then runs `docker compose <files> -p <project> down --volumes --remove-orphans`, which removes the project's containers, networks and the volumes it declared; a volume marked `external` is never removed. Containers that a restart policy brought back are found by the project label, and the stop checks that no container or volume with the label is left.

A stop that leaves anything sets the launch to `kept` with a detail such as `web pid 4121 did not stop` or `db compose project ah-d37a0812-db left volumes ah-d37a0812-db_data`.

## Lifetimes

`--until settled`, the default, keeps a launch running across turns. A session that keeps working after its work settled (a task that reported, a session whose PR merged) may launch again outside a settled worktree; archiving it stops those too, since archiving always settles. `settleWork`, which runs for every way a session's work settles (report, archive, a watched PR merging, `work-clean`), marks the session's launches to stop, even for a session with no worktree. The work cleanup loop stops marked launches first, side by side, then cleans worktrees. `cleanWork` also stops every running or kept launch of the session, and of any session whose launch runs in a folder inside the worktree, right before `git worktree remove`, so a worktree is never removed under a running server. When something is left, the work is kept with `cleanup_reason` `launch` and the details in `kept_paths`, and the work panel's Check again stops them again.

Starts, settling and cleanup are ordered by one lock. A start holds it from its checks until its row is written; settling marks the session's launches and settles its worktree under it, and cleanup marks the worktree's launches under it. A start therefore either writes its row before they look, and is stopped with the rest, or finds its folder in settled work, or its session archived, and is refused.

`--until turn` launches are marked to stop when the observer sees the session's turn complete; a launch started up to a second after the completion counts, since Codex states a completion in whole seconds.

`agenthail run stop <name>` stops one at once and answers with the outcome.

## Restarts

Launches run in their own session, so a daemon stop, restart or update does not end them: the macOS service sets `AbandonProcessGroup`, Homebrew's plist kills only the daemon's own process group, and the systemd unit uses `KillMode=process`. A restarted daemon reads each running launch again by its leader's start time and its marker: one still running stays `running`, one that is gone becomes `exited`. Only a launch this daemon started has its exit code, from `wait`.

Ended launches and their logs are dropped after 7 days.

## Data

`work_launches`, primary key `id`, indexed by `session_id`:

| Column | Meaning |
|---|---|
| `session_id`, `worktree_path` | who started it, and the worktree its folder is inside, if any |
| `name`, `kind` | `process` or `compose` |
| `argv`, `cwd`, `lifetime` | what runs where; `turn` or `settled` |
| `pid`, `pgid`, `process_start` | the leader and its start time, which guards against a reused pid |
| `marker` | the secret its processes carry; never shown |
| `ports`, `listening` | ports given (`[{name, port, service, target}]`) and ports seen listening |
| `compose_project`, `compose_args`, `volumes` | the project, the arguments that name it for `down`, and the volumes `down` removes |
| `output_dirs` | folders a build writes |
| `state` | `running`, `exited`, `stopped` or `kept` |
| `stop_reason`, `stop_detail`, `exit_code` | why it was stopped (`turn`, `settled`, `asked`), what was left, and how the leader exited |
| `log_path`, `started_at_ms`, `ended_at_ms` | |

The row is written before the process starts, so a crash between the two leaves a row, never an untracked process. The table is a session view input: each session row carries `launches [{id, name, kind, state, until, cwd, pid, ports, listening, composeProject, volumes, outputDirs, exitCode, stopReason, detail, log, startedAt, endedAt}]`, the newest 20, for the apps and the disk extension.
