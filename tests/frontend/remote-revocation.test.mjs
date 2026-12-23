import { test } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import vm from 'node:vm'
import ts from 'typescript'
import { ref, computed, watch } from 'vue'
import { LatestQuery } from '../../packages/ui/query.ts'
import { adminAPI } from '../../packages/ui/admin-api.ts'

function remotePanel(request) {
  const source = fs.readFileSync(new URL('../../apps/ui/src/RemotePanel.vue', import.meta.url), 'utf8').match(/<script setup lang="ts">([\s\S]*?)<\/script>/)[1]
  const code = ts.transpileModule(source + '\nexports.test={refresh,stopSession,search,grantChanged,inventory,activeSessions,error,loadError,hostID,notice};', {compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText
  let stop
  const context = {exports:{},Error,defineProps:()=>({request}),document:{hidden:false},setInterval,clearInterval,setTimeout,clearTimeout,require(name) {
    if (name === 'vue') return {ref,computed,watch,onMounted:()=>{},onUnmounted:callback=>{stop=callback}}
    if (name.endsWith('/admin-api')) return {adminAPI}
    if (name.endsWith('/query')) return {LatestQuery}
    if (name.endsWith('/remote')) return {remotePermissions:[]}
    return {}
  }}
  vm.runInNewContext(code, context)
  return {ui:context.exports.test,stop}
}

test('stopping a remote session remains visible when the following read fails', async () => {
  let offline = false
  const {ui,stop} = remotePanel(async (_, method) => {
    if (method === 'DELETE') { offline = true; return {revoked:true} }
    if (offline) throw Error('refresh failed')
    return {hosts:[],users:{},sessions:[{id:'session',state:'active'}],next_after:''}
  })
  try {
    await ui.refresh()
    assert.equal(ui.activeSessions.value.length, 1)
    await ui.stopSession('session')
    assert.equal(ui.activeSessions.value.length, 0)
    assert.equal(ui.inventory.value.sessions[0].state, 'closed')
    assert.equal(ui.error.value, '')
    assert.equal(ui.loadError.value, 'refresh failed')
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
    assert.deepEqual(urls, ['/netgo/v2/admin/remote/inventory?after=old&q=', '/netgo/v2/admin/remote/inventory?after=&q=A%26B'])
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
