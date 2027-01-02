import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { expiryInput, expiryPayload } from '../../packages/ui/editor.ts'
import { closeReasonLabel, sessionPermissions, sessionStates, hostAccessLabel, hostStatusLabel, remoteCapabilities } from '../../packages/ui/remote.ts'

test('host inventory matches service, Android and iOS fields', () => {
  const { hosts } = JSON.parse(readFileSync(new URL('../contracts/remote-inventory.json', import.meta.url), 'utf8'))
  for (const host of hosts) {
    assert.notEqual(hostStatusLabel(host.status), '状态未知')
    assert.match(hostAccessLabel(host.require_consent, host.desktop_scope), /需要已登录的桌面/)
    assert.equal(typeof host.capabilities, 'number')
  }
})

test('remote availability uses authoritative states independently of the client clock', () => {
  const original = Date.now
  try {
    for (const offset of [-86400000, 86400000]) {
      Date.now = () => original() + offset
      assert.equal(hostStatusLabel('ready'), '主机就绪')
      assert.equal(hostStatusLabel('busy'), '正在使用')
      assert.equal(hostStatusLabel('vpn_disconnected'), 'VPN 未连接')
    }
    assert.equal(hostStatusLabel('unexpected'), '状态未知')
  } finally { Date.now = original }
})
test('unattended consent is distinct from a pre-login host service', () => {
  assert.equal(hostAccessLabel(false, 'logged_in_user'), '已授权连接免本机确认 · 需要已登录的桌面')
  assert.match(hostAccessLabel(true, 'logged_in_user'), /每次连接需要对方同意/)
  assert.match(hostAccessLabel(false, 'future-mode'), /运行条件未知/)
  for (const invalid of [undefined, null, 0, 'false']) {
    assert.match(hostAccessLabel(invalid, 'logged_in_user'), /确认方式未知/)
  }
})
test('grant edits retain view and remove unsupported capabilities', () => {
  assert.equal(remoteCapabilities(63, 7), 7)
  assert.equal(remoteCapabilities(2, 3), 3)
  assert.equal(remoteCapabilities(7, 1), 1)
  assert.equal(remoteCapabilities(1, 0), 0)
  assert.equal(remoteCapabilities(1, 2), 0)
  assert.equal(remoteCapabilities(NaN, 7), 0)
})
test('a daylight-saving gap cannot silently extend an expiry', () => {
  const prior = process.env.TZ
  try {
    process.env.TZ = 'America/New_York'
    assert.throws(() => expiryPayload('2026-03-08T02:30'), /时区/)
    assert.equal(expiryPayload('2026-03-08T03:30'), '2026-03-08T07:30:00.000Z')
  } finally {
    if (prior === undefined) delete process.env.TZ
    else process.env.TZ = prior
  }
})
test('editing a grant preserves its expiration instead of silently extending it', () => {
  const expiry = '2026-12-01T10:30:00.000Z'
  assert.equal(expiryPayload(expiryInput(expiry)), expiry)
  assert.equal(expiryInput('0001-01-01T00:00:00Z'), '')
  assert.equal(expiryPayload(''), undefined)
  assert.throws(() => expiryPayload('invalid'))
})

test('unchanged grant expiry preserves seconds and fractions across edits', () => {
  for (const expiry of ['2026-12-01T10:30:59.900Z', '2026-12-01T18:30:59.123456789+08:00']) {
    assert.equal(expiryPayload(expiryInput(expiry), expiry), expiry)
    assert.equal(expiryPayload('', expiry), undefined)
    const edited = expiryInput('2026-12-02T10:31:00Z')
    assert.equal(expiryPayload(edited, expiry), new Date(edited).toISOString())
  }
})


test('requested and policy permissions never count as confirmed access', () => {
  const pending = { requested_capabilities: 7, policy_capabilities: 3, capabilities: 3, activated_at: null, require_consent: false, approval: null }
  assert.deepEqual(sessionPermissions(pending).map(row => row[1]), ['观看、键鼠输入、音频', '观看、键鼠输入', '允许免确认', '尚未批准', '未激活', '未生效'])
  assert.notEqual(sessionStates.issued, sessionStates.confirming)
  const active = { ...pending, approval: 'automatic', capabilities: 1, activated_at: '2026-02-18T12:34:56Z' }
  assert.equal(sessionPermissions(active)[3][1], '自动放行')
  assert.equal(sessionPermissions({ ...active, approval: 'manual' })[3][1], '现场批准')
  assert.equal(sessionPermissions(active)[4][1], new Date(active.activated_at).toLocaleString())
  assert.deepEqual(sessionPermissions(active)[5], ['生效权限', '观看'])
  const previous = { ...active, close_reason: 'host_closed' }
  assert.deepEqual(sessionPermissions(previous)[5], ['当时生效', '观看'])
  const declined = { ...pending, close_reason: 'declined' }
  assert.deepEqual(sessionPermissions(declined).slice(3), [['主机上报', '未批准'], ['激活时间', '未激活'], ['当时生效', '未生效']])
})

test('remote history explains each early exit and keeps a fallback for unknown outcomes', () => {
  assert.equal(closeReasonLabel('declined'), '被控端拒绝连接')
  assert.equal(closeReasonLabel('setup_failed'), '会话初始化失败')
  assert.equal(closeReasonLabel('capture_failed'), '被控端画面采集失败')
  assert.equal(closeReasonLabel('decoder_failed'), '主控端画面解码失败')
  assert.equal(closeReasonLabel('unknown'), '结束原因未知')
})
