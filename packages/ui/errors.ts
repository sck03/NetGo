import { controlErrors } from './models.generated.ts'

export function requestError(code: unknown): string {
  if (typeof code !== 'string' || !code) return '请求失败'
  const key = code.split(':', 1)[0]
  if (key === 'login_expired') return '管理登录已到期，请重新登录。'
  return Object.hasOwn(controlErrors, key)
    ? controlErrors[key as keyof typeof controlErrors].message
    : '操作失败，请刷新后核对结果。'
}

export class RequestError extends Error {
  readonly code: string
  readonly status: number
  readonly retryAfter: number
  constructor(code: string, status: number, retryAfter = 0) {
    super(requestError(code))
    this.code = code
    this.status = status
    this.retryAfter = retryAfter
  }
}
