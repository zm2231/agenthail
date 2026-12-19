import "../../scripts/test-home.mjs"
import test from "node:test"
import assert from "node:assert/strict"
import { spawn } from "node:child_process"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { setTimeout as sleep } from "node:timers/promises"
import { fileURLToPath } from "node:url"

const script = fileURLToPath(new URL("../scripts/run-with-deadline.mjs", import.meta.url))

function run(args, input = "") {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [script, ...args], { stdio: ["pipe", "pipe", "pipe"] })
    let stdout = ""
    let stderr = ""
    child.stdout.on("data", chunk => { stdout += chunk })
    child.stderr.on("data", chunk => { stderr += chunk })
    child.on("error", reject)
    child.on("close", code => resolve({ code, stdout, stderr }))
    child.stdin.end(input)
  })
}


test("passes stdin, output and exit status through", async () => {
  const echo = "let s='';process.stdin.on('data',d=>s+=d).on('end',()=>{process.stdout.write(s.toUpperCase());process.exit(3)})"
  const result = await run(["30", "echo", "--", process.execPath, "-e", echo], "secrets")
  assert.equal(result.code, 3)
  assert.equal(result.stdout, "SECRETS")
  assert.equal(result.stderr, "")
})

test("stops a command that outlives its deadline, children included, and names it", async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "run-with-deadline-"))
  const heartbeat = path.join(dir, "heartbeat")
  const beat = `setInterval(()=>require('fs').appendFileSync(${JSON.stringify(heartbeat)},'.'),50)`
  const stall = `require('child_process').spawn(process.execPath,['-e',${JSON.stringify(beat)}],{stdio:'ignore'});setInterval(()=>{},1000)`
  try {
    const started = Date.now()
    const result = await run(["1", "wrangler secret bulk", "--", process.execPath, "-e", stall])
    assert.equal(result.code, 124)
    assert.ok(Date.now() - started < 10000)
    assert.match(result.stderr, /::error::wrangler secret bulk did not finish within 1s/)
    const beats = fs.readFileSync(heartbeat, "utf8").length
    assert.ok(beats > 0)
    await sleep(300)
    assert.equal(fs.readFileSync(heartbeat, "utf8").length, beats)
  } finally {
    fs.rmSync(dir, { recursive: true, force: true })
  }
})
