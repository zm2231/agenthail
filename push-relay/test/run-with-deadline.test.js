import "../../scripts/test-home.mjs"
import test from "node:test"
import assert from "node:assert/strict"
import { spawn } from "node:child_process"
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

function alive(pid) {
  try {
    process.kill(pid, 0)
    return true
  } catch {
    return false
  }
}

test("passes stdin, output and exit status through", async () => {
  const echo = "let s='';process.stdin.on('data',d=>s+=d).on('end',()=>{process.stdout.write(s.toUpperCase());process.exit(3)})"
  const result = await run(["30", "echo", "--", process.execPath, "-e", echo], "secrets")
  assert.equal(result.code, 3)
  assert.equal(result.stdout, "SECRETS")
  assert.equal(result.stderr, "")
})

test("stops a command that outlives its deadline, children included, and names it", async () => {
  const stall = "const c=require('child_process').spawn(process.execPath,['-e','setInterval(()=>{},1000)'],{stdio:'ignore'});console.log(c.pid);setInterval(()=>{},1000)"
  const started = Date.now()
  const result = await run(["1", "wrangler secret bulk", "--", process.execPath, "-e", stall])
  assert.equal(result.code, 124)
  assert.ok(Date.now() - started < 10000)
  assert.match(result.stderr, /::error::wrangler secret bulk did not finish within 1s/)
  const grandchild = Number(result.stdout.trim())
  assert.ok(grandchild > 0)
  assert.equal(alive(grandchild), false)
})
