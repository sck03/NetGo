import { test } from 'node:test'
import assert from 'node:assert/strict'
import { adminAPI } from '../../packages/ui/admin-api.ts'
import routes from '../contracts/admin-routes.json' with { type: 'json' }
import { authFailures, residentMemory } from '../../packages/ui/metrics.ts'
import { maxTrackedAuthFailures } from '../../packages/ui/models.generated.ts'

test('every admin API method sends the contracted verb, path and query', async () => {
  const calls = []
  const api = adminAPI(async (path, method = 'GET') => calls.push(`${method} ${path}`))
  assert.deepEqual(Object.keys(api).sort(), Object.keys(routes).sort())
  for (const [name, { route, args = [] }] of Object.entries(routes)) {
    await api[name](...args)
    assert.deepEqual(calls.splice(0), [route.replace('{id}', 'a%2Bb')], name)
  }
})

test('diagnostics distinguish missing, zero and saturated samples', () => {
  assert.equal(residentMemory(null), '暂无采样')
  assert.equal(residentMemory(0), '0 MiB')
  assert.equal(residentMemory(2 ** 21), '2 MiB')
  assert.equal(authFailures(0), '0')
  assert.equal(authFailures(maxTrackedAuthFailures), '至少 ' + maxTrackedAuthFailures)
})
