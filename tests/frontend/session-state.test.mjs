import { test } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import vm from 'node:vm'
import ts from 'typescript'
import { AdminSession } from '../../packages/ui/auth.ts'
import { useAdminPage } from '../../apps/ui/src/useAdminPage.ts'
import { useNavigation } from '../../apps/ui/src/navigation.ts'
import { adminAPI } from '../../packages/ui/admin-api.ts'
import { RequestError } from '../../packages/ui/errors.ts'
import { ref, computed, watch, nextTick } from 'vue'

function app() {
  const source = fs.readFileSync(new URL('../../apps/ui/src/App.vue', import.meta.url), 'utf8').match(/<script setup lang="ts">([\s\S]*?)<\/script>/)[1]
  const code = ts.transpileModule(source + '\nexports.test = {admin,logged,notice,initialPassword,showPassword,createdAlias,revealed,dismissPassword,state,createUser,saveUser,saveResource,deleteUser,deleteResource,logout,action,page,busy,refresh,error,readError,independentPage,serverVersion,startPolling,listPage,listAfter,auditPage,auditBefore,pendingRevision,restoredRevision,trackPolicy,filter};', { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText
  const context = { exports: {}, console, Error, setTimeout, clearTimeout, window: {confirm:()=>true}, require(name) {
    if (name==='vue') return {ref,computed,watch,onMounted:()=>{},onUnmounted:()=>{}}
    if(name.endsWith('/auth'))return {AdminSession}
    if(name.endsWith('/useAdminPage'))return {useAdminPage}
    if(name.endsWith('/navigation'))return {useNavigation}
    if(name.endsWith('/admin-api'))return {adminAPI}
    if(name.endsWith('/errors'))return {RequestError}
    throw Error('Unmapped app import ' + name)
  }}
  vm.runInNewContext(code,context)
  return context.exports.test
}

test('pending delivery clears only after observing a matching, healthy, current gateway', async () => {
  const ui = app()
  ui.admin.onActiveChange(true)
  let current = { runtime: { checks: [{name:'gateway', status:'ok'}] }, revision:6, observed_revision:6, gateway_recovering:false, last_error:'' }
  ui.admin.request = async () => current
  ui.trackPolicy(8)
  ui.trackPolicy(7)
  for (const [revision,observed_revision,gateway_recovering] of [[6,6,false],[8,7,false],[8,8,true]]) {
    current = {...current,revision,observed_revision,gateway_recovering}
    await ui.refresh()
    assert.equal(ui.pendingRevision.value,8)
  }
  current = {...current,revision:9,observed_revision:9,gateway_recovering:false}
  await ui.refresh()
  assert.equal(ui.pendingRevision.value,0)
  assert.equal(ui.restoredRevision.value,9)
  ui.logout()
  assert.equal(ui.restoredRevision.value,0)
})

test('overview shortcuts select the right page and reset on ordinary navigation', async () => {
  const { page, destination } = useNavigation()
  for (const [target, section] of [['live', 'remote'], ['devices', 'sessions']]) {
    destination.value = target
    assert.equal(page.value, section)
    page.value = 'overview'
    page.value = section
    assert.equal(destination.value, section)
  }
})

test('failed navigation keeps committed rows and refresh cursor, diagnostics reopens at latest', async () => {
  const ui = app(), calls = []
  ui.admin.onActiveChange(true)
  Object.defineProperty(ui.admin, 'active', {value:true})
  ui.admin.request = async path => {
    calls.push(path)
    if (path.endsWith('after=bad')) throw Error('offline')
    return { users: {u: {id:path}}, events:[] }
  }
  ui.page.value = 'users'; await nextTick(); await ui.listPage('good'); await ui.listPage('bad')
  assert.equal(ui.listAfter.value,'good'); assert.match(ui.state.value.users.u.id,/after=good$/)
  await ui.refresh(); assert.match(calls.at(-1), /after=good$/)
  ui.page.value = 'diagnostics'; await nextTick(); await ui.refresh(); await ui.auditPage(42)
  assert.equal(ui.auditBefore.value,42)
  calls.length = 0
  await ui.refresh()
  assert.deepEqual(calls, ['/netgo/v5/admin/summary'])
  assert.equal(ui.auditBefore.value, 42)
  ui.page.value = 'overview'; await nextTick(); ui.page.value = 'diagnostics'; await nextTick(); await ui.refresh()
  assert.equal(ui.auditBefore.value,0); assert.equal(calls.at(-1),'/netgo/v5/admin/audit')
})

test('account polling pauses when hidden, resumes on focus and waits for completed reads', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  globalThis.document = Object.assign(new EventTarget(), { hidden: false })
  globalThis.window = new EventTarget()
  const ui = app()
  ui.admin.onActiveChange(true)
  let revision = 1, reads = 0
  ui.admin.request = async () => { reads++; return {users:{u:{id:'u',status:revision === 1 ? 'active' : 'expired',edit_revision:revision}}} }
  ui.page.value = 'users'; await nextTick(); await ui.refresh()
  const stop = ui.startPolling()
  t.after(() => { stop(); delete globalThis.document; delete globalThis.window })
  await ui.refresh()
  const initialReads = reads
  t.mock.timers.tick(29999); await Promise.resolve()
  assert.equal(reads, initialReads)
  revision = 2
  document.hidden = true; document.dispatchEvent(new Event('visibilitychange'))
  t.mock.timers.tick(31000); await Promise.resolve()
  assert.equal(reads, initialReads)
  document.hidden = false; document.dispatchEvent(new Event('visibilitychange'))
  await ui.refresh()
  assert.equal(reads, initialReads + 1)
  assert.equal(ui.state.value.users.u.status, 'expired')
  window.dispatchEvent(new Event('focus')); await ui.refresh()
  assert.equal(reads, initialReads + 2)
  ui.busy.value = true; window.dispatchEvent(new Event('focus')); await Promise.resolve()
  assert.equal(reads, initialReads + 2)
  ui.busy.value = false
  const pending = Promise.withResolvers()
  ui.admin.request = () => { reads++; return pending.promise }
  t.mock.timers.tick(30000); await Promise.resolve()
  assert.equal(reads, initialReads + 3)
  t.mock.timers.tick(60000); await Promise.resolve()
  assert.equal(reads, initialReads + 3)
  pending.resolve({})
  await ui.refresh()
  ui.page.value = 'sessions'; await nextTick()
  t.mock.timers.tick(60000); await Promise.resolve()
  assert.equal(reads, initialReads + 3)
  ui.logout()
})

test('catalog filters supersede old cursors, persist per page and are cleared at logout', async () => {
  const ui = app(), calls = []
  ui.admin.onActiveChange(true)
  ui.admin.request = async path => { calls.push(path); return {users:{}} }
  ui.page.value = 'users'
  await ui.refresh()
  await ui.listPage('later')
  ui.filter.value.q = 'Team + 北京'
  ui.filter.value.status = 'active'
  await ui.refresh()
  const query = new URL(calls.at(-1), 'https://localhost').searchParams
  assert.equal(query.get('q'), 'Team + 北京')
  assert.equal(query.get('after'), '')
  assert.equal(query.get('status'), 'active')
  ui.page.value = 'resources'
  assert.equal(ui.filter.value.q,'')
  ui.page.value = 'users'
  assert.equal(ui.filter.value.status, 'active')
  ui.logout()
  assert.equal(ui.filter.value.q, '')
})

test('expiry clears the session while retaining the login prompt', async () => {
  const ui = app()
  ui.admin.onActiveChange(true)
  ui.admin.token = 'expired-test-session'
  ui.admin.expiresAt = 0
  await ui.refresh()
  assert.equal(ui.logged.value, false)
  assert.equal(ui.error.value, '管理登录已到期，请重新登录。')
  assert.equal(ui.readError.value, '')
})

test('logout clears the one-time password and every page observes session invalidation', async () => {
  const ui=app()
  ui.admin.onActiveChange(true)
  ui.admin.request=async path=>path==='/netgo/v5/admin/users'?{initial_password:'temporary-test-password'}:{}
  assert(await ui.createUser({Alias:'alice',Email:'alice@example.test',Name:'Alice'}))
  assert.equal(ui.initialPassword.value,'temporary-test-password')
  assert(!ui.notice.value.includes('temporary-test-password'))
  ui.admin.logout()
  assert.equal(ui.logged.value,false)
  assert.equal(ui.initialPassword.value,'')
  assert.equal(ui.notice.value,'')
  assert.equal(Object.keys(ui.state.value.users).length,0)
})

test('late account creation stays masked outside its page and cannot overwrite a pending result', async () => {
  const ui=app(), account={Alias:'alice',Email:'a@example.test',Name:'Alice'}
  ui.admin.onActiveChange(true)
  let finish
  ui.admin.request=async (_,method)=>method==='POST' ? new Promise(resolve=>{finish=resolve}) : {}
  ui.page.value='users'; await nextTick()
  const pending=ui.createUser(account)
  ui.page.value='remote'; await nextTick()
  finish({user:{alias:'alice',id:'1'},initial_password:'only-once'})
  await pending
  assert.equal(ui.showPassword.value,false)
  assert.equal(ui.createdAlias.value,'alice')
  await ui.action(async()=>{})
  assert.equal(await ui.createUser(account),false)
  ui.page.value='users'; await nextTick()
  assert.equal(ui.showPassword.value,false)
  ui.revealed.value=true
  assert.equal(ui.showPassword.value,true)
  ui.page.value='resources'; await nextTick()
  assert.equal(ui.showPassword.value,false)
  ui.dismissPassword()
  assert.equal(ui.initialPassword.value,'')
  const stale=ui.createUser(account)
  ui.logout(); ui.admin.onActiveChange(true)
  finish({user:{id:'1'},initial_password:'old-session'})
  await stale
  assert.equal(ui.initialPassword.value,'')
  ui.logout()
})

test('navigation loads the selected page while an unrelated action is pending', async () => {
  const ui=app(), requests=[]
  ui.admin.onActiveChange(true)
  ui.admin.request=async path=>{requests.push(path);return {users:{alice:{id:'alice'}}}}
  let complete
  const pending=ui.action(()=>new Promise(resolve=>{complete=resolve}))
  ui.page.value='users'
  await nextTick()
  await Promise.resolve()
  assert.equal(ui.busy.value,true)
  assert.equal(requests.length,1)
  assert.match(requests[0],/section=users/)
  complete()
  await pending
  assert.equal(ui.state.value.users.alice.id,'alice')
  ui.logout()
})

test('independent panels do not depend on summary and preserve the server version', async () => {
  const ui = app(), requests = []
  ui.admin.onActiveChange(true)
  ui.admin.request = async path => { requests.push(path); return {runtime:{version:'test-version'}} }
  await ui.refresh()
  ui.admin.request = async path => { requests.push(path); throw Error('summary unavailable') }
  for (const page of ['sessions', 'remote']) {
    ui.page.value = page
    await nextTick(); await ui.refresh()
    assert.equal(ui.independentPage.value, true)
    assert.equal(ui.readError.value, '')
    assert.equal(ui.serverVersion.value, 'test-version')
  }
  assert.equal(requests.length, 1)
  ui.logout()
  assert.equal(ui.serverVersion.value, '')
})

test('a completed mutation supersedes a page query started while saving', async () => {
  const ui=app()
  ui.admin.onActiveChange(true)
  let finishCreate, finishOldRead, reads=0
  ui.admin.request=path=>{
    if(path==='/netgo/v5/admin/users') return new Promise(resolve=>{finishCreate=resolve})
    if(++reads===1) return new Promise(resolve=>{finishOldRead=resolve})
    return Promise.resolve({users:{new:{id:'new'}}})
  }
  const saving=ui.createUser({Alias:'new',Email:'new@example.test',Name:'New'})
  ui.page.value='users'
  await nextTick();await Promise.resolve()
  finishCreate({user:{id:'new'}})
  await saving
  finishOldRead({users:{old:{id:'old'}}})
  await Promise.resolve();await Promise.resolve()
  assert.equal(reads,2)
  assert.equal(ui.state.value.users.new.id,'new')
  assert.equal(ui.state.value.users.old,undefined)
  ui.logout()
})

test('overview polling recovers without erasing action failures or repeating successful writes', async () => {
  const ui = app()
  ui.admin.onActiveChange(true)
  Object.defineProperty(ui.admin, 'active', {get: () => true})
  let offline = true, writes = 0
  ui.admin.request = async path => {
    if (path === '/netgo/v5/admin/users') { writes++; return {initial_password:'one-time'} }
    if (offline) throw 'offline'
    return {}
  }
  assert.equal(await ui.createUser({Alias:'new',Email:'new@example.test',Name:'New'}), true)
  assert.equal(ui.readError.value, 'offline')
  assert.equal(ui.initialPassword.value, 'one-time')
  await ui.action(async () => { throw 'write failed' })
  offline = false
  await ui.refresh()
  assert.equal(ui.readError.value, '')
  assert.equal(ui.error.value, 'write failed')
  assert.equal(writes, 1)
  ui.logout()
})

for (const [section, save, remove, version] of [
  ['users', 'saveUser', 'deleteUser', 'edit_revision'],
  ['resources', 'saveResource', 'deleteResource', 'edit_token'],
]) {
  test(`${section} apply server mutations even when the following list read fails`, async () => {
    const ui = app()
    ui.admin.onActiveChange(true)
    Object.defineProperty(ui.admin, 'active', {get: () => true})
    ui.admin.request = async () => ({})
    ui.page.value = section
    await nextTick(); await ui.refresh()
    const previous = {id:'item',alias:'Account',name:'old',[version]:1}
    const saved = {...previous,name:'normalized by server',[version]:2}
    ui.state.value[section].item = previous
    let writes = 0
    ui.admin.request = async (_, method, body) => {
      if (method === 'PUT') { writes++; return saved }
      if (method === 'DELETE') {
        assert.equal(body[version], saved[version])
        writes++; return {deleted:true}
      }
      throw Error('list unavailable')
    }
    assert.equal(await ui[save]({...previous,name:'draft'}), true)
    assert.equal(ui.state.value[section].item.name, saved.name)
    assert.equal(ui.state.value[section].item[version], 2)
    assert.equal(ui.readError.value, 'list unavailable')
    assert.equal(ui.error.value, '')
    assert.equal(await ui[remove](saved), true)
    assert.equal(ui.state.value[section].item, undefined)
    assert.equal(writes, 2)
    ui.logout()
  })
}

test('a conflicting mutation leaves data unchanged and reports an action failure', async () => {
  const ui = app()
  ui.admin.onActiveChange(true)
  Object.defineProperty(ui.admin, 'active', {get: () => true})
  ui.admin.request = async () => ({})
  ui.page.value = 'users'; await nextTick(); await ui.refresh()
  ui.state.value.users.u = {id:'u',name:'current',edit_revision:2}
  ui.admin.request = async (_, method) => {
    if (method === 'PUT') throw new RequestError('edit_conflict', 409)
    throw Error('offline')
  }
  assert.equal(await ui.saveUser({id:'u',name:'stale draft',edit_revision:1}), false)
  assert.equal(ui.state.value.users.u.edit_revision, 2)
  assert.ok(ui.error.value)
  assert.equal(ui.readError.value, 'offline')
  ui.logout()
})

test('deleted account stays removed after a read failure', async () => {
  const ui = app()
  ui.admin.onActiveChange(true)
  Object.defineProperty(ui.admin, 'active', {get: () => true})
  ui.admin.request = async () => ({})
  ui.page.value = 'users'; await nextTick(); await ui.refresh()
  const user = {id:'u',alias:'User',disabled:false}
  ui.state.value.users.u = user
  ui.admin.request = async (_, method) => {
    if (method === 'DELETE') return {deleted:true}
    throw Error('offline')
  }
  assert.equal(await ui.deleteUser(user), true)
  assert.equal(ui.state.value.users.u, undefined)
  assert.equal(ui.readError.value, 'offline')
  ui.logout()
})

test('created account is applied before a failed page refresh', async () => {
  const ui = app()
  ui.admin.onActiveChange(true)
  Object.defineProperty(ui.admin, 'active', {get: () => true})
  ui.admin.request = async () => ({})
  ui.page.value = 'users'; await nextTick(); await ui.refresh()
  ui.admin.request = async (_, method) => {
    if (method === 'POST') return {user:{id:'created',edit_revision:1},initial_password:'once'}
    throw Error('offline')
  }
  assert.equal(await ui.createUser({Alias:'new',Email:'new@example.test',Name:'New'}), true)
  assert.equal(ui.state.value.users.created.edit_revision, 1)
  assert.equal(ui.initialPassword.value, 'once')
  assert.equal(ui.readError.value, 'offline')
  ui.logout()
})
