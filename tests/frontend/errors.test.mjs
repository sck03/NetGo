import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { requestError, RequestError } from '../../packages/ui/errors.ts'
import { controlErrors } from '../../packages/ui/models.generated.ts'

test('domain conflicts follow the same server/UI contract', () => {
  const contracts = JSON.parse(readFileSync(new URL('../contracts/errors.json', import.meta.url), 'utf8'))
  for (const { code, status } of contracts) {
    const error = new RequestError(code, status)
    assert.equal(controlErrors[code].status, status)
    assert.equal(error.code, code)
    assert.equal(error.status, status)
    assert.notEqual(error.message, requestError("unknown_server_code"), `missing user-facing adaptation for ${code}`)
  }
})

test('administrative invariants and gateway status have actionable messages', () => {
  assert.match(requestError('last_permanent_administrator'), /不过期/)
  assert.match(requestError('gateway_revision_pending'), /重新同步/)
  assert.match(requestError('remote_user_inactive'), /无法授予/)
  assert.match(requestError('edit_conflict'), /载入最新设置/)
  assert.match(requestError('control_unavailable'), /稍后重试/)
  assert.match(requestError('account_conflict'), /用户名、邮箱/)
  assert.match(requestError('session_conflict'), /连接列表/)
  const conflict = new RequestError('edit_conflict', 409)
  assert.equal(conflict.code, 'edit_conflict')
  assert.equal(conflict.status, 409)
  assert.equal(conflict.message, requestError('edit_conflict'))
  assert.equal(requestError(undefined), '请求失败')
  assert.match(requestError('new_server_error'), /操作失败/)
  assert.match(requestError('invalid_remote_grant'), /观看权限/)
  assert.match(requestError('internet_resource_requires_bypass'), /旁路由/)
  assert.match(requestError('gateway_apply_failed'), /重新同步/)
  assert.match(requestError('forbidden'), /权限/)
  assert.match(requestError('not_found'), /不存在/)
})
