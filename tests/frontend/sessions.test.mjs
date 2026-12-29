import { test } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import vm from 'node:vm'
import ts from 'typescript'
import { ref, computed } from 'vue'
import { LatestQuery } from '../../packages/ui/query.ts'
import { adminAPI } from '../../packages/ui/admin-api.ts'

function panel(request) {
  const source = fs.readFileSync(new URL('../../apps/ui/src/SessionPanel.vue', import.meta.url), 'utf8').match(/<script setup lang="ts">([\s\S]*?)<\/script>/)[1]
  const code = ts.transpileModule(source + '\nexports.test={refresh,navigate,revoke,sessions,inventory,sessionAfter,deviceAfter,sessionError,deviceError,sessionLoaded,deviceLoaded,busy,actionError,notice};', {compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText
  let stop
  const context={exports:{},Error,defineProps:()=>({request}),setInterval,clearInterval,document:{hidden:false},require(name){
    if(name==='vue')return {ref,computed,onMounted:()=>{},onUnmounted:callback=>{stop=callback}}
    if (name.endsWith('/admin-api')) return {adminAPI}
    if(name.endsWith('/query'))return {LatestQuery}
    return {}
  }}
  vm.runInNewContext(code,context)
  const ui = context.exports.test
  return {...ui,error:computed(()=>ui.sessionError.value || ui.deviceError.value),stop}
}

test('first partial failure keeps successful sessions visible and actionable', async () => {
  let offline = true
  const ui = panel(async (path, method) => {
    if (method === 'DELETE') return {deleted:true}
    if (path.includes('/devices?')) {
      if (offline) throw Error('devices offline')
      return {devices:[],next_after:''}
    }
    return {sessions:[{id:'lease',device_id:'device'}],next_after:''}
  })
  await ui.refresh()
  assert.equal(ui.sessionLoaded.value, true)
  assert.equal(ui.deviceLoaded.value, false)
  assert.equal(ui.busy.value, false)
  assert.equal(ui.sessions.value.sessions[0].id, 'lease')
  offline = false
  await ui.navigate('devices', '')
  assert.equal(ui.deviceLoaded.value, true)
  assert.equal(ui.sessionLoaded.value, true)
  assert.equal(ui.error.value, '')
  ui.stop()
})

test('navigating devices does not swallow an in-flight session failure', async () => {
  const pending = Promise.withResolvers()
  const ui = panel(path=>path.includes('/sessions?') ? pending.promise : Promise.resolve({}))
  const refresh = ui.refresh()
  await ui.navigate('devices','next')
  pending.reject(Error('sessions offline'))
  await refresh
  assert.equal(ui.deviceLoaded.value,true)
  assert.equal(ui.error.value,'sessions offline')
  ui.stop()
})

test('a failed revocation retains the device when the list cannot refresh', async () => {
  let attempted = false
  const ui = panel(async (path, method) => {
    if (method === 'DELETE') { attempted = true; throw Error('device still in use') }
    if (attempted) throw Error('offline')
    if (path.includes('/sessions?')) return { sessions: [], next_after: '' }
    return { devices: [{ id: 'd' }] }
  })
  await ui.refresh()
  await ui.revoke('devices', ['d'])
  assert.equal(ui.inventory.value.devices[0].id, 'd')
  assert.equal(ui.actionError.value, 'device still in use')
  assert.equal(ui.error.value, 'offline')
  assert.equal(ui.notice.value, '')
  ui.stop()
})

test('device and lease pages retain independent cursors and owner labels', async () => {
  const calls=[]
  const ui=panel(async path=>{
    calls.push(path)
    const url=new URL(path,'https://test.example')
    return url.pathname.endsWith('/sessions')
      ? {sessions:[{id:'active',owner:'Alice'}],next_after:'active'}
      : {devices:[{id:url.searchParams.get('after')||'first',owner:'Bob'}],next_after:'device-page-2'}
  })
  await ui.refresh()
  assert.equal(ui.sessions.value.sessions[0].id,'active')
  await ui.navigate('devices','device-page-2')
  assert.equal(ui.sessionAfter.value,'')
  assert.equal(ui.deviceAfter.value,'device-page-2')
  assert.equal(ui.sessions.value.sessions[0].owner,'Alice')
  await ui.navigate('sessions','active')
  assert.equal(ui.deviceAfter.value,'device-page-2')
  assert.equal(ui.inventory.value.devices[0].owner,'Bob')
  assert.equal(ui.inventory.value.devices[0].id,'device-page-2')
  assert.equal(calls.filter(path=>path.startsWith('/netgo/v4/admin/devices?after=')).length,2)
  ui.stop()
})

test('leaving the page during revocation does not schedule new reads', async () => {
  const deleted=Promise.withResolvers(),calls=[]
  const ui=panel((path,method)=>{calls.push(path);return method==='DELETE'?deleted.promise:Promise.resolve({})})
  const saving=ui.revoke('devices', ['obsolete', 'remaining'])
  ui.stop()
  deleted.resolve({deleted:true})
  await saving
  assert.deepEqual(calls,['/netgo/v4/admin/devices/obsolete'])
})

test('recovered reads clear read failures but retain failed revocations', async () => {
  let offline = true
  const ui = panel(async (_, method) => {
    if (method === 'DELETE') throw Error('revoke failed')
    if (offline) throw Error('offline')
    return {}
  })
  await ui.refresh()
  assert.equal(ui.error.value, 'offline')
  offline = false
  await ui.refresh()
  assert.equal(ui.error.value, '')
  await ui.revoke('devices', ['device'])
  await ui.refresh()
  assert.equal(ui.actionError.value, 'revoke failed')
  assert.equal(ui.error.value, '')
  ui.stop()
})

test('successful device revocation survives failed refresh', async () => {
  let offline = false
  const ui = panel(async (path, method) => {
    if (method === 'DELETE') { offline = true; return {deleted:true} }
    if (offline) throw Error('refresh offline')
    if (path.includes('/sessions?')) return {sessions:[{id:'lease',device_id:'device'}],next_after:''}
    return {devices:[{id:'device'}]}
  })
  await ui.refresh()
  await ui.revoke('devices', ['device'])
  assert.equal(ui.sessions.value.sessions.length, 0)
  assert.equal(ui.inventory.value.devices.length, 0)
  assert.equal(ui.actionError.value, '')
  assert.equal(ui.error.value, 'refresh offline')
  ui.stop()
})


test('partial batch revocation does not repeat a write or discard the failed row when offline', async () => {
  const deleted = []
  const ui = panel(async (path, method) => {
    if (method === 'DELETE') {
      deleted.push(path.split('/').at(-1))
      if (path.endsWith('/b')) throw Error('not available')
      return {deleted:true}
    }
    if (deleted.length) throw Error('offline')
    if (path.includes('/sessions?')) return {sessions:[{id:'lease',device_id:'a'}],next_after:''}
    return {devices:[{id:'a'}, {id:'b'}, {id:'c'}], next_after:''}
  })
  await ui.refresh()
  await ui.revoke('devices', ['a', 'b', 'a', 'c'])
  assert.deepEqual(deleted, ['a', 'b', 'c'])
  assert.deepEqual(Array.from(ui.inventory.value.devices, row => row.id), ['b'])
  assert.equal(ui.sessions.value.sessions.length, 0)
  assert.match(ui.notice.value, /2 项/)
  assert.match(ui.actionError.value, /1 项.*not available/)
  ui.stop()
})
