type Draft = { capabilities: number; expiry: string; edit_token: string }

// Owned by the panel. Keep the original token so a conflict stays visible
// when a user returns to a host after another administrator changed it.
export class GrantDrafts {
  private baseline?: Draft
  private values = new Map<string, Draft>()

  loaded({ capabilities, expiry, edit_token }: Draft) {
    this.baseline = { capabilities, expiry, edit_token }
  }

  leave(host: string, user: string, { capabilities, expiry, edit_token }: Draft) {
    if (!host || !user || !this.baseline) return
    if (this.baseline.capabilities === capabilities && this.baseline.expiry === expiry && this.baseline.edit_token === edit_token) return
    this.values.set(JSON.stringify([host, user]), { capabilities, expiry, edit_token })
  }

  take(host: string, user: string) {
    const key = JSON.stringify([host, user])
    const draft = this.values.get(key)
    this.values.delete(key)
    return draft
  }
}
