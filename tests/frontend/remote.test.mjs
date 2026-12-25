import { test } from 'node:test'
import assert from 'node:assert/strict'
import { expiryInput, expiryPayload } from '../../packages/ui/editor.ts'
import { hostAccessLabel, hostStatusLabel, remoteCapabilities } from '../../packages/ui/remote.ts'

test('remote availability uses authoritative states independently of the client clock', () => {
  const original = Date.now
  try {
    for (const offset of [-86400000, 86400000]) {
      Date.now = () => original() + offset
      assert.equal(hostStatusLabel('ready'), '主机就绪')
      assert.equal(hostStatusLabel('busy'), '正在使用')
      assert.equal(hostStatusLabel('vpn_offline'), 'VPN 未连接')
    }
    assert.equal(hostStatusLabel('unexpected'), '状态未知')
  } finally { Date.now = original }
})
test('unattended consent is distinct from a pre-login host service', () => {
  assert.equal(hostAccessLabel(false, 'user_session'), '已授权连接免本机确认 · 需要已登录的桌面')
  assert.match(hostAccessLabel(true, 'user_session'), /每次连接需要对方同意/)
  assert.match(hostAccessLabel(false, 'future-mode'), /运行条件未知/)
  for (const invalid of [undefined, null, 0, 'false']) {
    assert.match(hostAccessLabel(invalid, 'user_session'), /确认方式未知/)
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
