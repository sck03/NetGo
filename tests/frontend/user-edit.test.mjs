import { test } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import vm from 'node:vm'
import ts from 'typescript'
import * as vue from 'vue'
import { parse, compileScript } from '@vue/compiler-sfc'
import { renderToString } from '@vue/server-renderer'
import { adminAPI } from '../../packages/ui/admin-api.ts'
import * as editor from '../../packages/ui/editor.ts'
import { maxRequestBytes } from '../../packages/ui/models.generated.ts'

test('account size guard counts escaped UTF-8 bytes of the exact PUT body', () => {
  const user = { name: '汉"字', alias: 'ignored', resources: [''] }
  const room = maxRequestBytes - Buffer.byteLength(JSON.stringify(editor.userUpdate(user)))
  user.resources[0] = 'x'.repeat(room)
  assert.equal(editor.userUpdateTooLarge(user), false)
  user.resources[0] += 'x'
  assert.equal(editor.userUpdateTooLarge(user), true)
})

test('account requests cannot overwrite later edits or send invalid aliases', async () => {
  const user = {id:'u', name:'old', resources:['nas'], edit_revision:1}
  const gate = Promise.withResolvers()
  let sent, created
  const props = {users:[user], save: value => { sent = value; return gate.promise }, create: async a => { created = a; return true }}
  const {descriptor} = parse(fs.readFileSync(new URL('../../apps/ui/src/UserPanel.vue', import.meta.url),'utf8'))
  const script = descriptor.scriptSetup.content + '\nObject.assign(exports,{draft,edit,save,account,create,validationError,expiry});'
  const context = {Blob, exports:{}, defineProps:()=>props, require:name=>name==='vue' ? vue : editor}
  vm.runInNewContext(ts.transpileModule(script,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,context)
  const p = context.exports
  p.edit(user)
  const pending = p.save()
  p.draft.value.resources.push('printer')
  gate.resolve(true)
  await pending
  assert.deepEqual([...sent.resources],['nas'])
  assert.deepEqual([...p.draft.value.resources],['nas','printer'])
  const second = p.save()
  p.expiry.value = '2031-01-01T12:00'
  await second
  assert.ok(p.draft.value, 'editing only the expiry must keep the draft open')
  await p.save()
  assert.equal(sent.expires_at, new Date('2031-01-01T12:00').toISOString())
  assert.equal(p.draft.value, null)
  for (const Alias of ['', '-invalid', 'a b', '中', 'x'.repeat(64)]) {
    p.account.value.Alias = Alias
    await p.create()
    assert.match(p.validationError.value,/用户名/)
    assert.equal(created,undefined)
  }
  p.account.value.Alias = 'a_.-' + '9'.repeat(59)
  await p.create()
  assert.equal(created.Name.length,63)
})

test('account status renders the server decision and is omitted from mutation input', async () => {
  const user = { id: 'expired', alias: 'user', name: 'User', resources: [], role: 'user', status: 'expired', expires_at: '2099-01-01T00:00:00Z', disabled: false, delete_pending: false }
  const { descriptor } = parse(fs.readFileSync(new URL('../../apps/ui/src/UserPanel.vue', import.meta.url), 'utf8'))
  const script = compileScript(descriptor, { id: 'account-status', inlineTemplate: true })
  const context = { exports: {}, require: name => name.endsWith('/editor') ? editor : name === 'vue' ? vue : { __esModule: true, default: () => null } }
  vm.runInNewContext(ts.transpileModule(script.content, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText, context)
  const html = await renderToString(vue.createSSRApp(context.exports.default, {
    users: [user], resources: [], request: async () => ({}), busy: false, create: async () => true, save: async () => true, remove: async () => true,
  }))
  assert.match(html, /用户 · 已到期/)
  assert.doesNotMatch(html, /用户 · 正常/)
  let sent
  const saved = await adminAPI(async (_, method, input) => { assert.equal(method, 'PUT'); sent = input; return user }).saveUser(user)
  assert.deepEqual(Object.keys(sent).sort(), ['disabled', 'edit_revision', 'expires_at', 'max_devices', 'max_remote_sessions', 'max_sessions', 'name', 'resources', 'role'])
  assert.equal(saved.status, 'expired')
})

test('an open account editor detects a new revision without replacing the draft', async () => {
  const user = { id: 'u', alias: 'user', name: 'User', resources: ['nas'], edit_revision: 1, disabled: false }
  let saves = 0
  const props = vue.reactive({ users: [user], save: async () => { saves++; return true } })
  const source = fs.readFileSync(new URL('../../apps/ui/src/UserPanel.vue', import.meta.url), 'utf8')
  const { descriptor } = parse(source)
  const script = descriptor.scriptSetup.content + '\nObject.assign(exports, { edit, draft, stale, latest, save });'
  const editing = { Blob, exports: {}, defineProps: () => props, require: name => name.endsWith('/editor') ? editor : name === 'vue' ? vue : {} }
  vm.runInNewContext(ts.transpileModule(script, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText, editing)
  const panel = editing.exports
  panel.edit(user)
  panel.draft.value.name = 'My draft'
  props.users = [{ ...user, disabled: true, edit_revision: 2 }]
  assert.equal(panel.stale.value, true)
  assert.equal(panel.draft.value.name, 'My draft')
  await panel.save()
  assert.equal(saves, 0)
  panel.edit(panel.latest.value)
  assert.equal(panel.draft.value.disabled, true)
  assert.equal(panel.stale.value, false)
  await panel.save()
  assert.equal(saves, 1)
})


test('display name validation uses UTF-8 bytes before saving', async () => {
  let saves = 0
  const props = {users: [], save: async () => { saves++; return true }}
  const source = fs.readFileSync(new URL('../../apps/ui/src/UserPanel.vue', import.meta.url), 'utf8')
  const { descriptor } = parse(source)
  const script = descriptor.scriptSetup.content + '\nObject.assign(exports, { edit, save, validationError });'
  const context = {Blob, exports: {}, defineProps: () => props, require: name => name.endsWith('/editor') ? editor : name === 'vue' ? vue : {}}
  vm.runInNewContext(ts.transpileModule(script, {compilerOptions: {module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022}}).outputText, context)
  const user = {id: 'u', name: '中'.repeat(86), resources: [], edit_revision: 1}
  props.users = [user]
  context.exports.edit(user)
  await context.exports.save()
  assert.equal(saves, 0)
  assert.match(context.exports.validationError.value, /256/)
  context.exports.edit({...user, name: '中'.repeat(85)})
  await context.exports.save()
  assert.equal(saves, 1)
})
