// Run from the repository root after cargo build -p l4a-server.
// Requires Node.js with WebSocket support, Chrome/Chromium, and OpenSSL.
import assert from 'node:assert/strict'
import { spawn, execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { createServer, request as httpRequest } from 'node:http'
import { connect } from 'node:net'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createServer as createTlsServer } from 'node:tls'
import { setTimeout as delay } from 'node:timers/promises'

const temp = await mkdtemp(join(tmpdir(), 'catalog-mcp-browser-'))
const servers = []
const sockets = new Set()
const children = []
let socket

async function listen(server) {
  servers.push(server)
  await new Promise((ready, reject) => server.listen(0, '127.0.0.1', ready).once('error', reject))
  return server.address().port
}

async function until(read) {
  for (let attempt = 0; attempt < 100; attempt++) {
    const value = await read().catch(() => undefined)
    if (value) return value
    await delay(100)
  }
  throw new Error('Browser fixture did not reach the expected state')
}

function launch(command, args) {
  const child = spawn(command, args, { stdio: 'ignore' })
  children.push(child)
  return new Promise((resolve, reject) => {
    child.once('spawn', resolve)
    child.once('error', reject)
  })
}

try {
  const keyPath = join(temp, 'server.key')
  const certPath = join(temp, 'server.pem')
  execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes',
    '-subj', '/CN=localhost', '-days', '1', '-keyout', keyPath, '-out', certPath],
    { stdio: 'ignore' })

  const callbacks = []
  const redirect = `http://127.0.0.1:${await listen(createServer((req, res) => {
    if (req.url.startsWith('/callback?')) callbacks.push(req.url)
    res.end('MCP client callback')
  }))}/callback`
  const reserve = createServer()
  await new Promise((ready, reject) => reserve.listen(0, '127.0.0.1', ready).once('error', reject))
  const backendPort = reserve.address().port
  const backend = `http://127.0.0.1:${backendPort}`
  await new Promise(resolve => reserve.close(resolve))
  const proxy = createTlsServer({
    key: await readFile(keyPath), cert: await readFile(certPath),
  }, client => {
    const upstream = connect(backendPort, '127.0.0.1')
    sockets.add(client)
    sockets.add(upstream)
    client.on('error', () => upstream.destroy())
    upstream.on('error', () => client.destroy())
    client.on('close', () => {
      sockets.delete(client)
      upstream.destroy()
    })
    upstream.on('close', () => {
      sockets.delete(upstream)
    })
    client.pipe(upstream)
    upstream.pipe(client)
  })
  const origin = `https://127.0.0.1:${await listen(proxy)}`
  const resource = `${origin}/mcp`
  const config = join(temp, 'catalog.toml')
  await writeFile(config, `
[server]
db_path = "./browser.db"
[admin]
password = "browser-fixture-password"
[sync]
enable_incremental_sync = false
enable_backfill = false
[mcp]
enabled = true
origin = "${origin}"
`)
  const executable = resolve(process.env.L4A_SERVER_BIN ?? 'target/debug/l4a-server')
  const server = spawn(executable, ['--config', config, '--bind', new URL(backend).host],
    { cwd: temp, stdio: 'ignore' })
  children.push(server)
  await new Promise((resolve, reject) => server.once('spawn', resolve).once('error', reject))
  await until(async () => (await fetch(`${backend}/.well-known/oauth-authorization-server`)).ok)

  await launch(process.env.CHROME_BIN ?? 'google-chrome', [
    '--headless', '--no-first-run', '--disable-gpu', '--no-proxy-server', '--ignore-certificate-errors',
    '--remote-debugging-port=0', `--user-data-dir=${temp}/chrome`, 'about:blank',
  ])
  const devtoolsPort = await until(async () =>
    (await readFile(join(temp, 'chrome', 'DevToolsActivePort'), 'utf8')).split('\n')[0])
  const target = await until(async () =>
    (await (await fetch(`http://127.0.0.1:${devtoolsPort}/json/list`)).json()).find(target => target.type === 'page'))
  socket = new WebSocket(target.webSocketDebuggerUrl)
  await new Promise((resolve, reject) => {
    socket.addEventListener('open', resolve, { once: true })
    socket.addEventListener('error', reject, { once: true })
  })
  const pending = new Map()
  let id = 0
  socket.addEventListener('message', event => {
    const message = JSON.parse(event.data)
    const handler = pending.get(message.id)
    if (!handler) return
    pending.delete(message.id)
    if (message.error) handler.reject(new Error(message.error.message))
    else handler.resolve(message.result)
  })
  function command(method, params = {}) {
    const requestId = ++id
    return new Promise((resolve, reject) => {
      pending.set(requestId, { resolve, reject })
      socket.send(JSON.stringify({ id: requestId, method, params }))
    })
  }

  const verifier = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789'
  const challenge = createHash('sha256').update(verifier).digest('base64url')
  const regResp = await fetch(`${backend}/mcp/oauth/register`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ client_name: 'BrowserClient', redirect_uris: [redirect] }),
  })
  assert.equal(regResp.status, 201)
  const { client_id: clientId } = await regResp.json()

  const state = 'browser & <">shortcircuit'
  const authorize = new URL('/mcp/oauth/authorize', origin)
  authorize.search = new URLSearchParams({
    response_type: 'code', client_id: clientId, redirect_uri: redirect, resource,
    code_challenge: challenge, code_challenge_method: 'S256', state,
  })
  await command('Page.navigate', { url: authorize.href })
  const callback = new URL(await until(async () => callbacks.shift()), redirect)
  assert.equal(callback.origin, new URL(redirect).origin)
  assert.equal(callback.searchParams.get('state'), state)
  assert.equal(callback.searchParams.get('iss'), origin)
  const code = callback.searchParams.get('code')
  assert.ok(code)

  const response = await fetch(`${backend}/mcp/oauth/token`, {
    method: 'POST',
    body: new URLSearchParams({
      grant_type: 'authorization_code',
      client_id: clientId,
      redirect_uri: redirect,
      resource,
      code,
      code_verifier: verifier,
    }),
  })
  assert.equal(response.status, 200)
  const { access_token: accessToken } = await response.json()
  assert.ok(accessToken)

  const mcpResp = await new Promise((resolve, reject) => {
    const req = httpRequest(`${backend}/mcp`, {
      method: 'POST',
      headers: {
        Host: new URL(origin).host,
        Accept: 'application/json, text/event-stream',
        'Content-Type': 'application/json',
        Authorization: `Bearer ${accessToken}`,
      },
    }, res => {
      const chunks = []
      res.on('data', chunk => chunks.push(chunk))
      res.on('end', () => resolve({
        status: res.statusCode,
        body: Buffer.concat(chunks).toString('utf8'),
      }))
    })
    req.on('error', reject)
    req.end(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list', params: {} }))
  })
  assert.equal(mcpResp.status, 200)
  const mcpBody = JSON.parse(mcpResp.body)
  assert.equal(mcpBody.result.tools.length, 2)
  console.log('Chrome completed OAuth short-circuit redirect and token flow without a consent page')
} finally {
  socket?.close()
  for (const child of children) {
    if (child.exitCode === null && child.signalCode === null && child.pid) {
      const stopped = new Promise(resolve => child.once('exit', resolve))
      child.kill()
      await stopped
    }
  }
  for (const active of sockets) active.destroy()
  for (const server of servers) server.close()
  await rm(temp, { recursive: true, force: true, maxRetries: 3 })
}
