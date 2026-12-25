import { test } from 'node:test'
import assert from 'node:assert/strict'
import { GrantDrafts } from '../../packages/ui/grant-drafts.ts'

test('grant edits stay scoped to host and user with the original version', () => {
  const drafts = new GrantDrafts()
  const form = { capabilities: 1, expiry: '', edit_token: 'first' }
  drafts.loaded(form)
  drafts.leave('a', 'b', form)
  assert.equal(drafts.take('a', 'b'), undefined)
  form.capabilities = 3
  drafts.leave('a', 'b', form)
  form.edit_token = 'second'
  drafts.loaded(form)
  assert.equal(drafts.take('b', 'a'), undefined)
  assert.deepEqual(drafts.take('a', 'b'), { ...form, edit_token: 'first' })
  assert.equal(drafts.take('a', 'b'), undefined)
})
