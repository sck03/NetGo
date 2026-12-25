import { test } from 'node:test'
import assert from 'node:assert/strict'
import { visiblePoll, pollDelay } from '../../packages/ui/poll.ts'

test('visible polling backs off and discards a late completion after unmount', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  globalThis.document = Object.assign(new EventTarget(), { hidden: false })
  t.after(() => { delete globalThis.document })
  let calls = 0, complete
  const stop = visiblePoll(() => {
    calls++
    if (calls === 3) return new Promise(resolve => { complete = resolve })
  }, () => pollDelay(calls === 1, false))
  t.mock.timers.tick(5000)
  assert.equal(calls, 2)
  t.mock.timers.tick(14999)
  assert.equal(calls, 2)
  t.mock.timers.tick(30001)
  assert.equal(calls, 3)
  stop()
  complete()
  await Promise.resolve()
  t.mock.timers.tick(30000)
  assert.equal(calls, 3)
  assert.equal(pollDelay(true, true), 30000)
})

test('a hidden page owns no interval and resumes exactly once per visibility transition', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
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
