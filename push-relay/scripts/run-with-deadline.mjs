// Runs a command with a hard deadline. A command that outlives it is stopped
// with its whole process group (wrangler's bin re-spawns node), reported as a
// GitHub Actions error naming the command, and exits 124 so the step fails
// fast and can be rerun.
import { spawn } from "node:child_process"
import { constants } from "node:os"
import { pathToFileURL } from "node:url"

export const DEADLINE_EXIT_CODE = 124

function usage() {
  return "usage: run-with-deadline.mjs <seconds> <label> -- <command> [args...]"
}

export function parseArgs(argv) {
  const separator = argv.indexOf("--")
  if (separator !== 2 || argv.length < 4) throw new Error(usage())
  const seconds = Number(argv[0])
  if (!Number.isFinite(seconds) || seconds <= 0) throw new Error(`deadline must be a positive number of seconds: ${argv[0]}`)
  const label = argv[1].trim()
  if (!label) throw new Error(usage())
  return { seconds, label, command: argv[3], args: argv.slice(4) }
}

function signalGroup(child, signal) {
  try {
    process.kill(-child.pid, signal)
  } catch (error) {
    const exited = child.exitCode !== null || child.signalCode !== null
    // macOS can answer EPERM instead of ESRCH for a group that has just ended.
    if (error.code !== "ESRCH" && !(exited && error.code === "EPERM")) throw error
  }
}

export function runWithDeadline({ seconds, label, command, args, killGraceMs = 5000 }) {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, { stdio: "inherit", detached: true })
    let timedOut = false
    let killTimer
    const deadline = setTimeout(() => {
      timedOut = true
      process.stderr.write(`::error::${label} did not finish within ${seconds}s; stopped it so the step fails and can be rerun\n`)
      signalGroup(child, "SIGTERM")
      killTimer = setTimeout(() => signalGroup(child, "SIGKILL"), killGraceMs)
    }, seconds * 1000)
    const forward = signal => () => signalGroup(child, signal)
    const onInt = forward("SIGINT")
    const onTerm = forward("SIGTERM")
    process.on("SIGINT", onInt)
    process.on("SIGTERM", onTerm)
    const finish = () => {
      clearTimeout(deadline)
      process.off("SIGINT", onInt)
      process.off("SIGTERM", onTerm)
    }
    child.on("error", error => {
      finish()
      clearTimeout(killTimer)
      reject(error)
    })
    child.on("exit", (code, signal) => {
      finish()
      if (timedOut) {
        signalGroup(child, "SIGKILL")
        clearTimeout(killTimer)
        resolve(DEADLINE_EXIT_CODE)
        return
      }
      resolve(signal ? 128 + constants.signals[signal] : code)
    })
  })
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    process.exitCode = await runWithDeadline(parseArgs(process.argv.slice(2)))
  } catch (error) {
    process.stderr.write(`${error.message}\n`)
    process.exitCode = 1
  }
}
