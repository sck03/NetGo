import { test } from 'node:test'
import assert from 'node:assert/strict'
import { adminAPI } from '../../packages/ui/admin-api.ts'
import routes from '../contracts/admin-routes.json' with { type: 'json' }

test('every admin API method sends the contracted verb, path and query', async () => {
  const calls = []
  const api = adminAPI(async (path, method = 'GET') => calls.push(`${method} ${path}`))
  assert.deepEqual(Object.keys(api).sort(), Object.keys(routes).sort())
  for (const [name, { route, args = [] }] of Object.entries(routes)) {
    await api[name](...args)
    assert.deepEqual(calls.splice(0), [route.replace('{id}', 'a%2Bb')], name)
  }
})
