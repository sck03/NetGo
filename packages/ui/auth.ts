import { protocolVersion, type LoginResponse, type PendingChange } from './models.generated.ts'
import { RequestError } from './errors.ts'
import { nextRefresh, retryDelay } from './auth-refresh.ts'
type Health = { site_id: string; server_unix: number; protocol: number; capabilities: string[] }
const enc = new TextEncoder()
export const b64 = (b: Uint8Array) => btoa(String.fromCharCode(...b)).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '')
const random = () => b64(crypto.getRandomValues(new Uint8Array(32)))
const digest = async (s: string) => new Uint8Array(await crypto.subtle.digest('SHA-256', enc.encode(s)))
const hex = (b: Uint8Array) => Array.from(b, x => x.toString(16).padStart(2, '0')).join('')

export function validateHealth(value: unknown, expectedSite = '') {
  const health = (value && typeof value === 'object' ? value : {}) as Partial<Health>
  const required = ['native-auth-v1', 'device-signature-v1', 'leases-v1', 'profile-revision-v1', 'admin-v1', 'diagnostics-v1']
  const capabilities = health.capabilities
  if (health.protocol !== protocolVersion || !Array.isArray(capabilities) || !required.every(x => capabilities.includes(x))) throw Error('服务端协议不兼容，请使用匹配版本的客户端和服务端')
  if (typeof health.site_id !== 'string' || !health.site_id || (expectedSite && health.site_id !== expectedSite)) throw Error('站点身份不一致')
  {
    if (typeof health.server_unix !== 'number' || !Number.isSafeInteger(health.server_unix) || health.server_unix < 946684800 || health.server_unix > 4102444800) throw Error('服务端时间格式无效')
  }
  return health.site_id as string
}

export class AdminSession {
  private readonly onActiveChange: (active: boolean, reason?: RequestError) => void
  private readonly onPendingChange: (revision: number) => void
  constructor(onActiveChange: (active: boolean, reason?: RequestError) => void = () => {}, onPendingChange: (revision: number) => void = () => {}) {
    this.onActiveChange = onActiveChange
    this.onPendingChange = onPendingChange
  }
  private key: CryptoKeyPair | null = null
  private token = ''
  private refreshToken = ''
  private expiresAt = 0
  private refreshAt = 0
  private refreshFailure: unknown = null
  private generation = 0
  private refreshing: Promise<void> | null = null
  private requests = new Set<Promise<unknown>>()
  private pending = new Set<AbortController>()
  private serverTime = 0
  private observedAt = 0
  private now() { return this.serverTime ? this.serverTime + performance.now() - this.observedAt : Date.now() }
  get active() { return !!this.token && !!this.key }

  private async send<T = unknown>(path: string, method: string, input?: unknown, signal?: AbortSignal, generation = this.generation): Promise<T> {
    signal?.throwIfAborted()
    const url = new URL(path, globalThis.location?.origin ?? 'https://localhost')
    if (!path.startsWith('/netgo/v5/') || !url.pathname.startsWith('/netgo/v5/') || /[#\r\n]/.test(path)) throw Error('无效的管理请求')
    // Use the serialized request target for both proof and transport.
    path = url.pathname + url.search
    if (generation !== this.generation) throw Error('管理登录已取消')
    const token = this.token, key = this.key
    const body = input === undefined ? '' : JSON.stringify(input)
    const headers: Record<string, string> = { 'Content-Type': 'application/json', 'X-NetGo-Protocol': String(protocolVersion) }
    if (token && key) {
      const stamp = String(Math.floor(this.now() / 1000)), nonce = random()
      const message = [method, path, stamp, nonce, hex(await digest(body)), hex(await digest(token))].join('\n')
      headers.Authorization = 'Bearer ' + token
      headers['X-NetGo-Time'] = stamp
      headers['X-NetGo-Nonce'] = nonce
      headers['X-NetGo-Signature'] = b64(new Uint8Array(await crypto.subtle.sign('Ed25519', key.privateKey, enc.encode(message))))
    }
    if (generation !== this.generation) throw Error('管理登录已取消')
    const controller = new AbortController()
    const abort = () => controller.abort()
    signal?.throwIfAborted()
    signal?.addEventListener('abort', abort, { once: true })
    this.pending.add(controller)
    const timeout = setTimeout(() => controller.abort(), 20000)
    try {
      const response = await fetch(path, { method, headers, body: body || undefined, cache: 'no-store', redirect: 'error', signal: controller.signal })
      const result = await response.json()
      if (generation !== this.generation) throw Error('管理登录已取消')
      if (!response.ok) {
        throw new RequestError(result.error, response.status, retryDelay(response.headers.get('Retry-After'), this.now()))
      }
      if (response.status === 202) {
        const receipt: PendingChange = result
        if (!Number.isSafeInteger(receipt?.pending_revision) || receipt.pending_revision < 1 || !receipt.result)
          throw new RequestError('protocol_incompatible', 426)
        this.onPendingChange(receipt.pending_revision)
        return receipt.result as T
      }
      return result as T
    } catch (error) {
      if (generation !== this.generation) throw Error('管理登录已取消')
      if (error instanceof RequestError && error.status === 401 && token && token === this.token && key === this.key) this.logout(error)
      throw error
    } finally {
      clearTimeout(timeout)
      this.pending.delete(controller)
      signal?.removeEventListener('abort', abort)
    }
  }

  private refresh() {
    if (this.refreshing) return this.refreshing
    const generation = this.generation, refreshToken = this.refreshToken
    // Requests may recheck their credential after upstream IO. Drain them
    // before rotation, keeping new requests behind the same barrier.
    const pending = Promise.allSettled([...this.requests]).then(() => {
      if (generation !== this.generation) throw Error('管理登录已取消')
      return this.send<LoginResponse>('/netgo/v5/auth/refresh', 'POST', { refresh_token: refreshToken })
    }).then(fresh => {
      if (generation !== this.generation) throw Error('管理登录已取消')
      this.token = fresh.token
      this.refreshToken = fresh.refresh_token || ''
      this.refreshAt = nextRefresh(this.now(), this.expiresAt, Date.parse(fresh.expires_at))
      this.expiresAt = Date.parse(fresh.expires_at)
      this.refreshFailure = null
    }).catch(error => {
      if (generation === this.generation) {
        // A lost response may have committed the rotation. Keep requests behind
        // the recovery barrier until the same refresh has succeeded.
        this.refreshFailure = error
        this.refreshAt = this.now() + Math.max(5000, error instanceof RequestError ? error.retryAfter : 0)
      }
      throw error
    }).finally(() => { if (this.refreshing === pending) this.refreshing = null })
    this.refreshing = pending
    return pending
  }

  async request<T = unknown>(path: string, method = 'GET', input?: unknown, signal?: AbortSignal): Promise<T> {
    signal?.throwIfAborted()
    if (this.token && this.now() >= this.expiresAt) {
      const reason = new RequestError('login_expired', 401)
      this.logout(reason)
      throw reason
    }
    const generation = this.generation
    if (this.refreshing) {
      await this.refreshing
    } else if (this.token && this.refreshToken && this.expiresAt - this.now() < 120000 && this.now() >= this.refreshAt) {
      await this.refresh()
    }
    if (this.refreshFailure) throw this.refreshFailure
    if (generation !== this.generation) throw Error('管理登录已取消')
    const pending = this.send<T>(path, method, input, signal)
    const requests = this.requests
    requests.add(pending)
    try { return await pending } finally { requests.delete(pending) }
  }

  async login(siteID: string, alias: string, password: string) {
    this.logout()
    const generation = this.generation
    const send = <T = unknown>(path: string, method: string, input?: unknown) => this.send<T>(path, method, input, undefined, generation)
    const health = await send<Health>('/netgo/v5/health', 'GET')
    siteID = validateHealth(health, siteID)
    if (generation !== this.generation) throw Error('管理登录已取消')
    this.serverTime = health.server_unix * 1000; this.observedAt = performance.now()
    const key = await crypto.subtle.generateKey({ name: 'Ed25519' }, false, ['sign', 'verify']) as CryptoKeyPair
    if (generation !== this.generation) throw Error('管理登录已取消')
    this.key = key
    const verifier = random()
    const publicKey = b64(new Uint8Array(await crypto.subtle.exportKey('raw', key.publicKey)))
    const begin = { client_type:'admin',site_id: siteID, public_key: publicKey, wireguard_key: btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(32)))), challenge: b64(await digest(verifier)) }
    try {
      const tx = await send<{ id: string; nonce: string }>('/netgo/v5/auth/transactions', 'POST', begin)
      const proof = ['netgo-native-v1', siteID, tx.id, tx.nonce].join('\n')
      const sign = async (s: string) => b64(new Uint8Array(await crypto.subtle.sign('Ed25519', key.privateKey, enc.encode(s))))
      await send('/netgo/v5/auth/transactions/' + tx.id + '/complete', 'POST', { Alias: alias, Password: password, Signature: await sign(proof) })
      password = ''
      const result = await send<LoginResponse>('/netgo/v5/auth/transactions/' + tx.id + '/exchange', 'POST', { Verifier: verifier, Signature: await sign(proof + '\nexchange\n' + verifier) })
      if (generation !== this.generation) throw Error('管理登录已取消')
      if (result.user.role !== 'admin') throw Error('此账号没有管理权限')
      this.token = result.token
      this.refreshToken = result.refresh_token || ''
      this.expiresAt = Date.parse(result.expires_at)
      this.onActiveChange(true)
      return result.user
    } catch (error) {
      if (generation === this.generation) this.logout()
      throw error
    }
  }

  logout(reason?: RequestError) {
    this.generation++
    for (const controller of this.pending) controller.abort()
    this.pending.clear()
    this.refreshing = null
    this.requests = new Set()
    this.token = ''
    this.refreshToken = ''
    this.expiresAt = 0
    this.refreshAt = 0
    this.refreshFailure = null
    this.key = null
    this.serverTime = this.observedAt = 0
    this.onActiveChange(false, reason)
  }
}
