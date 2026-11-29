import { test } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import vm from 'node:vm'
import ts from 'typescript'
import { ref, computed } from 'vue'
import { LatestQuery } from '../../packages/ui/query.ts'

test('stopping a remote session remains visible when the following read fails', async () => {
  const source = fs.readFileSync(new URL('../../apps/ui/src/RemotePanel.vue', import.meta.url), 'utf8').match(/<script setup lang="ts">([\s\S]*?)<\/script>/)[1]
  const code = ts.transpileModule(source + '\nexports.test={refresh,change,inventory,activeSessions,error,loadError};', {compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText
  let offline = false, stop
  const request = async (_, method) => {
    if (method === 'DELETE') { offline = true; return {revoked:true} }
    if (offline) throw Error('refresh failed')
    return {hosts:[],users:{},sessions:[{id:'session',state:'active'}],next_after:''}
  }
  const context = {exports:{},Error,defineProps:()=>({request}),document:{hidden:false},setInterval,clearInterval,setTimeout,clearTimeout,require(name) {
    if (name === 'vue') return {ref,computed,watch:()=>{},onMounted:()=>{},onUnmounted:callback=>{stop=callback}}
    if (name.endsWith('/query')) return {LatestQuery}
    if (name.endsWith('/remote')) return {remotePermissions:[]}
    return {}
  }}
  vm.runInNewContext(code, context)
  const ui = context.exports.test
  try {
    await ui.refresh()
    assert.equal(ui.activeSessions.value.length, 1)
    await ui.change('/netgo/v2/remote/sessions/session', 'DELETE')
    assert.equal(ui.activeSessions.value.length, 0)
    assert.equal(ui.inventory.value.sessions[0].state, 'closed')
    assert.equal(ui.error.value, '')
    assert.equal(ui.loadError.value, 'refresh failed')
  } finally { stop() }
})
