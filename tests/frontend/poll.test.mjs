import { test } from 'node:test'
import assert from 'node:assert/strict'
import { visiblePoll } from '../../packages/ui/poll.ts'

test('a hidden page owns no interval and resumes exactly once per visibility transition', t => {
  t.mock.timers.enable({ apis: ['setInterval'] })
  const doc = globalThis.document = Object.assign(new EventTarget(), { hidden: true })
  t.after(() => { delete globalThis.document })
  const show = hidden => { doc.hidden = hidden; doc.dispatchEvent(new Event('visibilitychange')) }
  const calls = []
  const stop = visiblePoll(() => calls.push('tick'), 5000, () => calls.push('resume'))
  t.mock.timers.tick(10000)
  assert.deepEqual(calls, [])
  show(false); show(false)
  t.mock.timers.tick(5000)
  show(true)
  t.mock.timers.tick(20000)
  show(false)
  stop()
  show(true); show(false)
  t.mock.timers.tick(10000)
  assert.deepEqual(calls, ['resume','tick','resume'])
})
