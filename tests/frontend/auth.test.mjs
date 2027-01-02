import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createHash, webcrypto } from 'node:crypto'
import { adminAPI } from '../../packages/ui/admin-api.ts'
import { AdminSession, validateHealth } from '../../packages/ui/auth.ts'
import { nextRefresh, retryDelay } from '../../packages/ui/auth-refresh.ts'
import { readFileSync } from 'node:fs'
const enc = new TextEncoder()
const unb64 = s => Buffer.from(s, 'base64url')
const sha = s => createHash('sha256').update(s).digest('hex')
const health = { protocol: 5, site_id: 'site', server_unix: Math.floor(Date.now()/1000), capabilities: ['native-auth-v1','device-signature-v1','leases-v1','profile-revision-v1','admin-v1','diagnostics-v1'] }
test('a committed policy edit preserves its token and schedules reconciliation only', async t => {
  const pending = []
  const session = new AdminSession(() => {}, revision => pending.push(revision))
  const result = {id: 'nas', edit_token: 'saved'}
  const response = t.mock.method(globalThis, 'fetch', async () => Response.json({pending_revision: 12, result}, {status: 202}))
  assert.deepEqual(await session.request('/netgo/v5/admin/resources/nas', 'PUT', {}), result)
  assert.deepEqual(pending, [12])
  assert.equal(response.mock.callCount(), 1)
})

test('search proof uses the URL actually sent for punctuation, Chinese and spaces', async t => {
  const fixture = server(t), upstream = globalThis.fetch
  globalThis.fetch = (path, options) => {
    const target = new URL(new Request('https://localhost' + path).url)
    return upstream(target.pathname + target.search, options)
  }
  const session = new AdminSession()
  await session.login('site', 'admin', 'password')
  const api = adminAPI(session.request.bind(session))
  const q = "O'Neil 中文 + 50%"
  for (const search of [api.userChoices, api.resourceChoices, api.inventory]) {
    await search('', q, new AbortController().signal)
    assert.equal(new URL(fixture.paths.at(-1), 'https://localhost').searchParams.get('q'), q)
  }
  await session.request("/netgo/v5/admin/users/choices?q=O'Neil")
  assert.match(fixture.paths.at(-1), /O%27Neil/)
})

test('refresh scheduling follows the shared native contract', () => {
  const fixture = JSON.parse(readFileSync(new URL('../contracts/connection.json', import.meta.url)))
  for (const c of fixture.refresh) assert.equal(nextRefresh(c.now*1000,c.previous*1000,c.expires*1000),c.next*1000,c.name)
  assert.equal(retryDelay('60',0),60000)
  assert.equal(retryDelay('invalid',0),0)
})

test('an account deadline does not rotate once per management request', async t => {
  const fixture = server(t), upstream = globalThis.fetch
  globalThis.fetch = async (path, options) => {
    const response = await upstream(path, options)
    if (!path.endsWith('/exchange') && !path.endsWith('/refresh')) return response
    const body = await response.json()
    body.expires_at = new Date(fixture.serverTime()*1000+90000).toISOString()
    return new Response(JSON.stringify(body))
  }
  const session = new AdminSession()
  await session.login('site','admin','password')
  for (let i=0;i<20;i++) await session.request('/netgo/v5/admin/state')
  assert.equal(fixture.paths.filter(p=>p.endsWith('/refresh')).length,1)
  assert.equal(fixture.paths.filter(p=>p.endsWith('/admin/state')).length,20)
})

test('rate limited rotation honors Retry-After and fences business reads', async t => {
  server(t)
  const upstream = globalThis.fetch, original = globalThis.performance
  let clock = 0, attempts = 0, reads = 0
  Object.defineProperty(globalThis,'performance',{configurable:true,value:{now:()=>clock}})
  t.after(()=>Object.defineProperty(globalThis,'performance',{configurable:true,value:original}))
  globalThis.fetch = async (path, options) => {
    if (path.endsWith('/refresh')) {
      attempts++
      if (attempts===1) return new Response(JSON.stringify({error:'rate_limited'}),{status:429,headers:{'Retry-After':'10'}})
      return new Response(JSON.stringify({token:'renewed',refresh_token:'refresh',expires_at:new Date(Date.now()+3600000).toISOString()}))
    }
    if (path.endsWith('/admin/state')) { reads++;return new Response('{}') }
    return upstream(path,options)
  }
  const session = new AdminSession()
  await session.login('site','admin','password')
  await assert.rejects(session.request('/netgo/v5/admin/state'), e=>e.code==='rate_limited')
  clock = 9999
  await assert.rejects(session.request('/netgo/v5/admin/state'), e=>e.code==='rate_limited')
  assert.equal(attempts,1);assert.equal(reads,0)
  clock = 10000
  await session.request('/netgo/v5/admin/state')
  assert.equal(attempts,2);assert.equal(reads,1)
})
test('page cancellation aborts fetch without clearing the management identity', async t => {
  server(t)
  const session = new AdminSession()
  await session.login('site', 'admin', 'password')
  await session.request('/netgo/v5/admin/state')
  const started = Promise.withResolvers()
  globalThis.fetch = (_, options) => { started.resolve(); return new Promise((_, reject) => options.signal.addEventListener('abort', () => reject(options.signal.reason), {once:true})) }
  const controller = new AbortController()
  const pending = session.request('/netgo/v5/admin/state', 'GET', undefined, controller.signal)
  await started.promise
  controller.abort()
  await assert.rejects(pending, {name:'AbortError'})
  assert.equal(session.active, true)
  session.logout()
})

for (const endpoint of ['/complete', '/admin/state']) test(`current 401 from ${endpoint} preserves the server error`, async t => {
  server(t)
  const upstream = globalThis.fetch
  globalThis.fetch = (path, options) => path.endsWith(endpoint)
    ? Promise.resolve(Response.json({error:'unauthorized'}, {status:401, headers:{'Retry-After':'2'}}))
    : upstream(path, options)
  const session = new AdminSession()
  const login = session.login('site','admin','password')
  const request = endpoint === '/complete' ? login : login.then(() => session.request('/netgo/v5/admin/state'))
  await assert.rejects(request, e => e.code === 'unauthorized' && e.status === 401 && e.retryAfter === 2000 && /身份验证/.test(e.message))
  assert.equal(session.active,false)
})

function server(t, role = 'admin', clockOffset = 0) {
  const original = globalThis.fetch
  const wallNow = Date.now
  let serverUnix = 0
  let publicKey, begin, token = 'first-token', sawRefresh = false
  const paths = []
  globalThis.fetch = async (path, options) => {
    paths.push(path)
    assert.equal(options.redirect, 'error')
    assert.equal(options.cache, 'no-store')
    assert.equal(options.headers['X-NetGo-Protocol'], '5')
    if (path.endsWith('/health')) { serverUnix = Math.floor((wallNow() + clockOffset) / 1000); return new Response(JSON.stringify({ ...health, server_unix: serverUnix })) }
    const body = options.body || '', data = body ? JSON.parse(body) : {}
    if (path.endsWith('/transactions')) {
      begin = data
      publicKey = await webcrypto.subtle.importKey('raw', unb64(begin.public_key), 'Ed25519', false, ['verify'])
    } else if (path.endsWith('/complete')) {
      const proof = 'netgo-native-v1\nsite\ntx\nnonce'
      assert(await webcrypto.subtle.verify('Ed25519', publicKey, unb64(data.Signature), enc.encode(proof)))
      assert.equal(data.Alias, 'admin')
    } else if (path.endsWith('/exchange')) {
      assert.equal(createHash('sha256').update(data.Verifier).digest('base64url'), begin.challenge)
      assert(await webcrypto.subtle.verify('Ed25519', publicKey, unb64(data.Signature), enc.encode('netgo-native-v1\nsite\ntx\nnonce\nexchange\n' + data.Verifier)))
    } else {
      const h = options.headers
      assert(Math.abs(Number(h['X-NetGo-Time']) * 1000 - wallNow() - clockOffset) < 2000)
      const proof = [options.method, path, h['X-NetGo-Time'], h['X-NetGo-Nonce'], sha(body), sha(token)].join('\n')
      assert.equal(h.Authorization, 'Bearer ' + token)
      assert(await webcrypto.subtle.verify('Ed25519', publicKey, unb64(h['X-NetGo-Signature']), enc.encode(proof)))
      if (path.endsWith('/refresh')) { assert.equal(data.refresh_token, 'refresh'); sawRefresh = true; token = 'renewed-token' }
    }
    let result = { ok: true }
    if (path.endsWith('/transactions')) result = { id: 'tx', nonce: 'nonce' }
    if (path.endsWith('/exchange') || path.endsWith('/refresh')) result = { token, refresh_token: 'refresh', expires_at: new Date(wallNow() + clockOffset + (sawRefresh ? 3600000 : 60000)).toISOString(), user: { role } }
    return new Response(JSON.stringify(result), { status: 200 })
  }
  t.after(() => { globalThis.fetch = original })
  return { paths, refreshed: () => sawRefresh, serverTime: () => serverUnix }
}

test('trusted server time signs requests despite skew and later client clock changes', async t => {
  for (const offset of [-3600000, 3600000]) await t.test(String(offset), async t => {
    const fixture = server(t, 'admin', offset), session = new AdminSession()
    await session.login('site', 'admin', 'password')
    const wallNow = Date.now
    t.after(() => { Date.now = wallNow })
    Date.now = () => wallNow() + 86400000
    await session.request('/netgo/v5/admin/state')
    assert(fixture.refreshed())
  })
})

test('management login proves PKCE/key ownership and refresh signs the old token', async t => {
  const fixture = server(t)
  const session = new AdminSession()
  await session.login('site', 'admin', 'test-password')
  await session.request('/netgo/v5/admin/state')
  assert(fixture.refreshed())
  assert(fixture.paths.includes('/netgo/v5/admin/state'))
})

test('ordinary users cannot retain an administrator session', async t => {
  server(t, 'user')
  await assert.rejects(new AdminSession().login('site', 'admin', 'test-password'), /管理权限/)
})

test('concurrent management requests share one refresh of the rotating credential', async t => {
  const fixture = server(t)
  const session = new AdminSession()
  await session.login('site', 'admin', 'test-password')
  await Promise.all(Array.from({ length: 20 }, () => session.request('/netgo/v5/admin/state')))
  assert.equal(fixture.paths.filter(path => path.endsWith('/refresh')).length, 1)
  assert.equal(fixture.paths.filter(path => path.endsWith('/admin/state')).length, 20)
  assert(session.active)
})

test('logout aborts a pending refresh and cannot revive the management session', async t => {
  server(t)
  const session = new AdminSession()
  await session.login('site', 'admin', 'test-password')
  const fetch = globalThis.fetch
  let entered, release, signal
  const started = new Promise(resolve => { entered = resolve })
  globalThis.fetch = (path, options) => {
    if (!path.endsWith('/refresh')) return fetch(path, options)
    signal = options.signal
    entered()
    return new Promise(resolve => { release = resolve })
  }
  const pending = session.request('/netgo/v5/admin/state')
  await started
  session.logout()
  assert(signal.aborted)
  release(new Response(JSON.stringify({ token: 'late-token', expires_at: new Date(Date.now() + 3600000).toISOString() })))
  await assert.rejects(pending, /取消/)
  assert.equal(session.active, false)
})

test('external URLs cannot receive management credentials', async t => {
  server(t)
  const session = new AdminSession()
  await session.login('site', 'admin', 'test-password')
  await assert.rejects(session.request('https://external.example/collect'), /无效/)
})

test('logout cancels a delayed login response', async t => {
  const original = globalThis.fetch
  let release, entered
  const started = new Promise(resolve => { entered = resolve })
  globalThis.fetch = () => { entered(); return new Promise(resolve => { release = resolve }) }
  t.after(() => { globalThis.fetch = original })
  const session = new AdminSession(), login = session.login('site', 'admin', 'password')
  await started; session.logout(); release(new Response(JSON.stringify({ id: 'tx', nonce: 'nonce' }), { status: 200 }))
  await assert.rejects(login, /取消/)
})

test('incompatible servers cannot receive administrator passwords', async t => {
  const original = globalThis.fetch, paths = []
  globalThis.fetch = async path => { paths.push(path); return new Response(JSON.stringify({ ...health, capabilities: ['native-auth-v1'] })) }
  t.after(() => { globalThis.fetch = original })
  await assert.rejects(new AdminSession().login('site','admin','secret'), /不兼容/)
  assert.deepEqual(paths, ['/netgo/v5/health'])
  assert.throws(() => validateHealth({ ...health, protocol: 2 }, 'site'), /不兼容/)
  assert.throws(() => validateHealth(health, 'another'), /身份/)
})

test('rotation waits for an in-flight mutation and blocks later requests', async t => {
 const fixture = server(t)
 const upstream = globalThis.fetch
 let release, entered
 const started = new Promise(resolve => { entered=resolve })
 globalThis.fetch = async (path, options) => {
  if (path.endsWith('/slow')) { entered(); return new Promise(resolve => {release=resolve}) }
  const response = await upstream(path, options)
  if (path.endsWith('/exchange')) { const result=await response.json();result.expires_at=new Date(fixture.serverTime()*1000+121000).toISOString();return new Response(JSON.stringify(result)) }
  return response
 }
 const original=globalThis.performance
 let clock=0
 Object.defineProperty(globalThis,'performance',{configurable:true,value:{now:()=>clock}})
 t.after(()=>Object.defineProperty(globalThis,'performance',{configurable:true,value:original}))
 const session=new AdminSession()
 await session.login('site','admin','password')
 const slow=session.request('/netgo/v5/admin/slow','POST',{name:'new account'})
 await started;clock=2000
 const fresh=session.request('/netgo/v5/admin/state')
 const later=session.request('/netgo/v5/admin/state')
 await new Promise(setImmediate)
 assert.equal(fixture.refreshed(),false)
 assert.equal(fixture.paths.filter(p=>p.endsWith('/state')).length,0)
 release(new Response(JSON.stringify({created:true})))
 assert.deepEqual(await slow,{created:true})
 await Promise.all([fresh,later])
 assert.equal(fixture.paths.filter(p=>p.endsWith('/refresh')).length,1)
 assert(session.active)
})

test('rejected credentials cancel a queued rotation without a deadlock', async t => {
 const fixture=server(t);const upstream=globalThis.fetch
 let rejectOld, slowEntered
 const slowStarted=new Promise(r=>slowEntered=r)
 globalThis.fetch=async (path,options)=>{
  if(path.endsWith('/slow')){slowEntered();return new Promise(r=>rejectOld=r)}
  const response=await upstream(path,options)
  if(path.endsWith('/exchange')){const body=await response.json();body.expires_at=new Date(fixture.serverTime()*1000+121000).toISOString();return new Response(JSON.stringify(body))}
  return response
 }
 const original=globalThis.performance;let clock=0
 Object.defineProperty(globalThis,'performance',{configurable:true,value:{now:()=>clock}})
 t.after(()=>Object.defineProperty(globalThis,'performance',{configurable:true,value:original}))
 const session=new AdminSession();await session.login('site','admin','password')
 const slow=session.request('/netgo/v5/admin/slow');const rejected=assert.rejects(slow,e=>e.code==='unauthorized' && e.status===401);await slowStarted;clock=2000
 const fresh=assert.rejects(session.request('/netgo/v5/admin/state'),/取消/)
 rejectOld(new Response(JSON.stringify({error:'unauthorized'}),{status:401}))
 await Promise.all([fresh,rejected])
 assert.equal(fixture.refreshed(),false)
 assert.equal(session.active,false)
})
