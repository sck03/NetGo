import { test } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import vm from 'node:vm'
import ts from 'typescript'
import { ref, computed, watch } from 'vue'
import { LatestQuery } from '../../packages/ui/query.ts'
import { adminAPI } from '../../packages/ui/admin-api.ts'

function remotePanel(request, component = 'RemotePanel', props = {}) {
  const source = fs.readFileSync(new URL('../../apps/ui/src/' + component + '.vue', import.meta.url), 'utf8').match(/<script setup lang="ts">([\s\S]*?)<\/script>/)[1]
  const bindings = component === 'RemoteLive'
    ? 'refresh,stopSession,page,scope,after,actionError,loadError,notice'
    : 'refresh,search,grantChanged,inventory,activeSessions,loadError,hostID,notice,sessionStopped,pane'
  const code = ts.transpileModule(source + '\nexports.test={' + bindings + '};', {compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText
  let stop
  const events = []
  const context = {exports:{},Error,defineProps:()=>({request,...props}),defineEmits:()=> (...args)=>events.push(args),window:{confirm:()=>true},document:{hidden:false},setInterval,clearInterval,setTimeout,clearTimeout,require(name) {
    if (name === 'vue') return {ref,computed,watch,onMounted:()=>{},onUnmounted:callback=>{stop=callback}}
    if (name.endsWith('/admin-api')) return {adminAPI}
    if (name.endsWith('/query')) return {LatestQuery}
    if (name.endsWith('/remote')) return {remotePermissions:[]}
    return {}
  }}
  vm.runInNewContext(code, context)
  return {ui:context.exports.test,stop,events}
}

test('stopping a remote session remains visible when the following read fails', async () => {
  let offline = false
  const {ui,stop,events} = remotePanel(async (_, method) => {
    if (method === 'DELETE') { offline = true; return {closed:true} }
    if (offline) throw Error('refresh failed')
    return {hosts:{},users:{},sessions:[{id:'session',state:'active'}],next_after:''}
  }, 'RemoteLive')
  try {
    await ui.refresh()
    assert.equal(ui.page.value.sessions.length, 1)
    await ui.stopSession('session')
    assert.equal(ui.page.value.sessions.length, 0)
    assert.deepEqual(events, [['stopped', 'session']])
    assert.equal(ui.actionError.value, '')
    assert.equal(ui.loadError.value, 'refresh failed')
  } finally { stop() }
})

test('live pages use global status filters and retire slow results on a scope change', async () => {
  const calls = [], pending = Promise.withResolvers()
  const {ui,stop} = remotePanel(async path => {
    calls.push(path)
    if (calls.length === 2) return pending.promise
    return {hosts:{},users:{},sessions:[{id:path.endsWith('pending')?'pending':'active'}],next_after:'h51'}
  }, 'RemoteLive', {activeOnly:true})
  try {
    await ui.refresh()
    const slow = ui.refresh('h51')
    await Promise.resolve()
    ui.scope.value = 'pending'
    assert.equal(ui.page.value, undefined)
    await ui.refresh()
    pending.resolve({sessions:[{id:'old'}]})
    await slow
    assert.equal(ui.after.value,'')
    assert.equal(ui.page.value.sessions[0].id,'pending')
    assert.deepEqual(calls, [
      '/netgo/v4/admin/remote/sessions?after=&scope=active',
      '/netgo/v4/admin/remote/sessions?after=h51&scope=active',
      '/netgo/v4/admin/remote/sessions?after=&scope=pending',
    ])
  } finally { stop() }
})

test('the live tab skips inventory polling and removes stopped sessions from cached host counts', async () => {
  const calls = []
  const {ui,stop} = remotePanel(async path => { calls.push(path) }, 'RemotePanel', {openLive:true})
  try {
    ui.inventory.value.sessions = [{id:'session',state:'active'}]
    await ui.refresh()
    assert.equal(ui.pane.value,'live')
    assert.deepEqual(calls,[])
    ui.sessionStopped('session')
    assert.equal(ui.inventory.value.sessions[0].state,'closed')
    assert.equal(ui.activeSessions.value.length,0)
  } finally { stop() }
})

test('a same-page refresh retires a vanished grant target', async () => {
  const {ui,stop} = remotePanel(async () => ({hosts:[],users:{},sessions:[],next_after:''}))
  try {
    ui.inventory.value.hosts = [{id:'gone'}]
    ui.hostID.value = 'gone'
    await ui.refresh()
    assert.equal(ui.hostID.value, '')
    assert.match(ui.notice.value, /重新选择/)
  } finally { stop() }
})

test('inventory polls wait for debounce and do not restart a slow first page', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const urls = []
  const pending = Promise.withResolvers()
  const {ui, stop} = remotePanel(async path => {
    urls.push(path)
    if (urls.length > 1) return pending.promise
    return {hosts:[],users:{},sessions:[],next_after:''}
  })
  try {
    await ui.refresh('old')
    ui.search.value = 'abc'
    await ui.refresh()
    ui.search.value = 'A&B'
    await ui.refresh()
    assert.equal(urls.length,1)
    t.mock.timers.tick(250)
    await Promise.resolve()
    const poll = ui.refresh()
    await Promise.resolve()
    pending.resolve({hosts:[{id:'found'}],users:{},sessions:[],next_after:''})
    await poll
    assert.deepEqual(urls, ['/netgo/v4/admin/remote/inventory?after=old&q=', '/netgo/v4/admin/remote/inventory?after=&q=A%26B'])
    assert.equal(ui.inventory.value.hosts[0].id, 'found')
  } finally { stop() }
})

test('grant mutations fence old sessions but preserve unchanged grants during a read outage', async () => {
  const {ui,stop} = remotePanel(async () => { throw Error('refresh failed') })
  ui.inventory.value.sessions = [
    {id:'old',grant_id:'g',policy_revision:1,state:'active'},
    {id:'current',grant_id:'g',policy_revision:2,state:'active'},
    {id:'other',grant_id:'other',policy_revision:1,state:'active'},
  ]
  try {
    ui.grantChanged('g', 2)
    await ui.refresh()
    assert.deepEqual(Array.from(ui.activeSessions.value, s=>s.id), ['current','other'])
    ui.grantChanged('g')
    await ui.refresh()
    assert.deepEqual(Array.from(ui.activeSessions.value, s=>s.id), ['other'])
    assert.equal(ui.loadError.value, 'refresh failed')
  } finally { stop() }
})
