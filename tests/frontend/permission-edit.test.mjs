import { test } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import vm from 'node:vm'
import ts from 'typescript'
import * as vue from 'vue'
import { parse } from '@vue/compiler-sfc'
import * as resources from '../../packages/ui/resources.ts'
import * as editor from '../../packages/ui/editor.ts'
import * as remote from '../../packages/ui/remote.ts'
import { LatestQuery } from '../../packages/ui/query.ts'
import { GrantDrafts } from '../../packages/ui/grant-drafts.ts'
import * as poll from '../../packages/ui/poll.ts'
import { useChoicePage } from '../../apps/ui/src/useChoicePage.ts'
import { adminAPI } from '../../packages/ui/admin-api.ts'

function panel(name, props, expose, emit = () => {}) {
  const { descriptor } = parse(fs.readFileSync(new URL('../../apps/ui/src/' + name + '.vue', import.meta.url), 'utf8'))
  const script = descriptor.scriptSetup.content + '\nObject.assign(exports, {' + expose + '});'
  const modules = {
    vue: { ...vue, onMounted() {}, onUnmounted() {} }, editor, resources, remote, poll,
    'admin-api': { adminAPI }, useChoicePage: { useChoicePage }, query: { LatestQuery }, 'grant-drafts': { GrantDrafts },
  }
  const context = { Blob, exports: {}, defineProps: () => props, defineEmits: () => emit, setTimeout, clearTimeout,
    document: { getElementById: () => null }, require(path) {
      const key = path.split('/').at(-1)
      assert.ok(Object.hasOwn(modules, key), 'Unmapped panel import ' + path)
      return modules[key]
    } }
  vm.runInNewContext(ts.transpileModule(script, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText, context)
  return context.exports
}

test('leaving an edit page is not a conflict, but a missing record cannot be saved', async () => {
  for (const [name, key, row] of [
    ['ResourcePanel', 'resources', {id:'r', name:'NAS', ports:[443], cidr:'10.0.0.1/32', edit_token:'t'}],
    ['UserPanel', 'users', {id:'u', name:'User', resources:[], edit_revision:1}],
  ]) {
    const props = vue.reactive({ [key]:[row], save:() => assert.fail('saved missing item') })
    const p = panel(name, props, 'edit, missing, stale, save')
    p.edit(row)
    props[key] = []
    assert.equal(p.missing.value, true)
    assert.equal(p.stale.value, false)
    await p.save()
    props[key] = [row]
    assert.equal(p.missing.value, false)
    assert.equal(p.stale.value, false)
  }
})

test('old grant results cannot overwrite a new selection even after switching back', async () => {
  for (const failed of [true, false]) {
    const props = vue.reactive({hostId:'a', request:async () => ({grants:[], users:{}, next_after:''})})
    const p = panel('RemoteGrants', props, 'change, actionError, notice, busy')
    const gate = Promise.withResolvers()
    const pending = p.change(() => gate.promise)
    props.hostId = 'b'; props.hostId = 'a'
    if (failed) gate.reject(new Error('stale'))
    else gate.resolve({id:'g',revision:1})
    await pending
    assert.equal(p.actionError.value, '')
    assert.equal(p.notice.value, '')
    assert.equal(p.busy.value, false)
  }
})

test('resource save keeps a newer draft while submitting a stable snapshot', async () => {
  const resource = { id:'nas', name:'NAS', cidr:'192.168.18.2/32', protocol:'tcp', ports:[443], enabled:true, edit_token:'first' }
  const gate = Promise.withResolvers()
  let sent
  const props = { resources:[resource], network:{local_cidrs:['192.168.18.0/24']}, save:r=>{sent=r;return gate.promise} }
  const p = panel('ResourcePanel',props,'edit, form, save')
  p.edit(resource)
  const pending = p.save()
  p.form.value.name = 'changed'
  gate.resolve(true)
  await pending
  assert.equal(sent.name,'NAS')
  assert.equal(p.form.value.name,'changed')
  await p.save()
  assert.equal(p.form.value,null)
})

test('resource conflict preserves the draft and prevents restoring disabled access', async () => {
  const resource = { id: 'nas', name: 'NAS', cidr: '192.168.18.2/32', protocol: 'tcp', ports: [443], enabled: true, edit_token: 'first' }
  let saves = 0
  const props = vue.reactive({ resources: [resource], save: async () => { saves++; return true } })
  const p = panel('ResourcePanel', props, 'edit, form, stale, save')
  p.edit(resource); p.form.value.name = 'My draft'
  props.resources = [{ ...resource, enabled: false, edit_token: 'second' }]
  assert.equal(p.stale.value, true)
  assert.equal(p.form.value.name, 'My draft')
  await p.save(); assert.equal(saves, 0)
})

test('expiry-only edit retains configured audio while the host has no audio', async () => {
  let grant = { id:'g', user_id:'u', host_id:'h', capabilities:7, edit_token:'first' }, sent
  const props = { hosts:[{id:'h',capabilities:3}], hostId:'h', request:async (_, method, body) => {
    if (method === 'PUT') { sent = body; return grant = {...grant,...body,edit_token:'next'} }
    return {grants:[grant],users:{},next_after:''}
  }}
  const p = panel('RemoteGrants', props, 'form, editGrant, save, refresh, toggle, availablePermissions')
  p.editGrant(grant); await p.refresh()
  assert.ok(p.availablePermissions.value.some(p => p.bit === 4))
  p.form.value.expiry = '2031-01-01T12:00'
  await p.save(); assert.equal(sent.capabilities, 7)
  p.toggle(4, false); await p.save(); assert.equal(sent.capabilities, 3)
})

test('grant refresh detects changes without overwriting draft authority or expiry', async () => {
  const grant = { id: 'g', user_id: 'u', host_id: 'h', capabilities: 3, expires_at: '0001-01-01T00:00:00Z', edit_token: 'first' }
  let saves = 0
  let current = grant
  const props = { hosts: [{id:'h',capabilities:3}], hostId:'h', request: async (path, method) => {
    if (method === 'PUT') saves++
    return {grants: path.includes('user_id=u') && current ? [current] : [], users: {}, next_after:''}
  } }
  const p = panel('RemoteGrants', props, 'form, editGrant, stale, reloadGrant, save, refresh')
  p.editGrant(grant); await p.refresh()
  p.form.value.expiry = '2030-01-01T12:00'
  current = { ...grant, capabilities: 1, edit_token: 'second' }
  await p.refresh()
  assert.equal(p.stale.value, true)
  assert.equal(p.form.value.expiry, '2030-01-01T12:00')
  await p.save(); assert.equal(saves, 0)
  p.reloadGrant(); assert.equal(p.form.value.capabilities, 1); assert.equal(p.stale.value, false)
  current = undefined; await p.refresh(); assert.equal(p.stale.value, true)
})

test('selected grant reuses a fresh visible page and falls back after pagination or deletion', async () => {
  let current = { id:'g', user_id:'u', host_id:'h', capabilities:3, edit_token:'first' }
  let listed = true
  const paths = []
  const props = {hosts:[{id:'h',capabilities:3}],hostId:'h',request:async path => {
    paths.push(path)
    return {grants:current && (listed || path.includes('user_id=u')) ? [current] : [],users:{u:'User'},next_after:'cursor'}
  }}
  const p = panel('RemoteGrants', props, 'editGrant,refresh,form,selectedGrant,stale')
  p.editGrant(current); await p.refresh()
  assert.equal(paths.some(path => path.includes('user_id=')), false)
  p.form.value.capabilities = 1
  listed = false; await p.refresh()
  assert.equal(paths.at(-1).includes('user_id=u'), true)
  assert.equal(p.form.value.capabilities, 1)
  current = undefined; await p.refresh()
  assert.equal(p.selectedGrant.value, undefined)
  assert.equal(p.stale.value, true)
})

test('deselecting a host retires pending grants and clears loading', async () => {
  const pending = Promise.withResolvers()
  const props = vue.reactive({ hosts: [{id:'h',capabilities:3}], hostId:'h', request: () => pending.promise })
  const p = panel('RemoteGrants', props, 'refresh, loading, page')
  const load = p.refresh()
  await Promise.resolve()
  assert.equal(p.loading.value, true)
  props.hostId = ''
  assert.equal(p.loading.value, false)
  pending.resolve({grants:[{id:'stale'}],users:{},next_after:''})
  await load
  assert.equal(p.page.value.grants.length, 0)
})

test('grant polling clears read failures and preserves action failures', async () => {
  let offline = true
  const props = { hosts: [{id:'h',capabilities:3}], hostId:'h', request: async (_, method) => {
    if (method === 'PUT') throw 'write failed'
    if (offline) throw 'offline'
    return {grants:[],users:{},next_after:''}
  } }
  const p = panel('RemoteGrants', props, 'refresh, change, error, actionError')
  await p.refresh()
  assert.equal(p.error.value, 'offline')
  offline = false
  await p.refresh()
  assert.equal(p.error.value, '')
  await p.change(() => props.request('/grants', 'PUT', {}))
  await p.refresh()
  assert.equal(p.actionError.value, 'write failed')
  assert.equal(p.error.value, '')
})

test('saved grant remains authoritative when subsequent reads fail', async () => {
  let current = { id: 'g', user_id: 'u', host_id: 'h', capabilities: 1, expires_at: '0001-01-01T00:00:00Z', edit_token: 'first' }
  let offline = false
  const props = { hosts: [{ id: 'h', capabilities: 3 }], hostId: 'h', request: async (_, method, body) => {
    if (method === 'PUT') {
      current = { ...current, ...body, edit_token: 'saved', active: true }
      offline = true
      return current
    }
    if (offline) throw 'read unavailable'
    return { grants: [current], users: { u: 'User' }, next_after: '' }
  } }
  const p = panel('RemoteGrants', props, 'form, editGrant, save, stale, notice, error, actionError, refresh, selectedGrant, page')
  p.editGrant(current); await p.refresh()
  p.form.value.capabilities = 3
  p.form.value.expiry = '2030-01-01T12:00'
  await p.save()
  assert.equal(p.form.value.capabilities, 3)
  assert.equal(p.form.value.expiry, '2030-01-01T12:00')
  assert.equal(p.form.value.edit_token, 'saved')
  assert.equal(p.selectedGrant.value.active, true)
  assert.equal(p.page.value.grants[0].capabilities, 3)
  assert.equal(p.page.value.grants[0].edit_token, 'saved')
  assert.equal(p.stale.value, false)
  assert.ok(p.notice.value)
  assert.equal(p.error.value, 'read unavailable')
  assert.equal(p.actionError.value, '')
  offline = false; await p.refresh()
  assert.equal(p.error.value, '')
  current = { ...current, capabilities: 1, edit_token: 'concurrent' }
  await p.refresh()
  assert.equal(p.stale.value, true)
  assert.equal(p.form.value.capabilities, 3)
})

test('revocation clears selected grant without a successful refresh', async () => {
  const grant = { id: 'g', user_id: 'u', host_id: 'h', capabilities: 3, edit_token: 'first' }
  let offline = false
  const props = { hosts: [{ id: 'h', capabilities: 3 }], hostId: 'h', request: async (_, method) => {
    if (method === 'DELETE') { offline = true; return { deleted: true } }
    if (offline) throw 'read unavailable'
    return { grants: [grant], users: {}, next_after: '' }
  } }
  const p = panel('RemoteGrants', props, 'form, editGrant, refresh, change, selectedGrant, stale, page')
  p.editGrant(grant); await p.refresh()
  assert.equal(await p.change(async () => { await props.request('/netgo/v2/admin/remote/grants/g', 'DELETE') }, grant), true)
  assert.equal(p.selectedGrant.value, undefined)
  assert.equal(p.page.value.grants.length, 0)
  assert.equal(p.form.value.edit_token, '')
  assert.equal(p.stale.value, false)
})

test('resource picker retains selected labels across pages and searches', async () => {
  const paths = []
  const props = vue.reactive({ modelValue: ['a'], resources: [{ id: 'a', name: 'Archive' }], disabled: false,
    request: async path => {
      paths.push(path)
      return path.includes('after=b') || path.includes('q=Gamma')
        ? { resources: [{ id: 'c', name: 'Gamma' }], next_after: '' }
        : { resources: [{ id: 'a', name: 'Archive' }, { id: 'b', name: 'Backup' }], next_after: 'b' }
    } })
  const p = panel('ResourcePicker', props, 'load, toggle, offPage, labels, page, search', (_, value) => { props.modelValue = value })
  await p.load()
  p.toggle('b', true); await vue.nextTick()
  await p.load('b'); await vue.nextTick()
  assert.deepEqual(Array.from(props.modelValue), ['a', 'b'])
  assert.deepEqual(Array.from(p.offPage.value), ['a', 'b'])
  assert.equal(p.labels.value.b, 'Backup')
  p.search.value = 'Gamma'; await vue.nextTick()
  await new Promise(resolve => setTimeout(resolve, 300))
  assert.ok(paths.at(-1).endsWith('after=&q=Gamma'))
  assert.equal(p.page.value.resources[0].id, 'c')
  assert.equal(p.labels.value.a, 'Archive')
  p.toggle('a', false); await vue.nextTick()
  assert.deepEqual(Array.from(props.modelValue), ['b'])
  assert.deepEqual(Object.keys(p.labels.value), ['b'])
})
