const messages: Record<string, string> = {
  unauthorized: '身份验证失败，请核对账号和密码后重新登录。',
  account_conflict: '账号信息发生冲突。请检查用户名、邮箱是否已存在，或刷新账号状态后重试。',
  session_conflict: '连接状态发生冲突。请刷新连接列表，确认已有连接后重试。',
  remote_access_disabled: '此账号未启用远程桌面，请联系管理员调整远控限额。',
  remote_session_limit: '远控连接数已达上限，请先结束已有连接或联系管理员。',
  remote_capacity_exceeded: '远控服务暂时繁忙，请稍后重试。',
  remote_capabilities_unavailable: '主机当前不支持新增的权限，请刷新主机状态后重新选择。',
  invalid_remote_grant_expiry: '授权到期时间必须晚于当前时间，也可以留空。',
  gateway_capacity_exceeded: '网关连接数已达上限，请稍后重试或联系管理员。',
  session_manager_stopped: '连接服务正在停止，请稍后重试。',
  edit_conflict: '内容已被其他操作修改。请载入最新设置，核对后保存。',
  control_capacity_exceeded: '服务暂时繁忙，请稍后重试；当前登录仍然有效。',
  account_creation_still_running: '创建任务仍在等待结果，请稍后核对。',
  account_creation_exists: '身份服务中已存在此账号，请先重新核对并清理，不能直接解除预留。',
  control_unavailable: '暂时无法连接身份或控制服务，请稍后重试。',
  rate_limited: '请求过于频繁，请稍后重试。',
  site_not_ready: '站点网关尚未就绪，请先完成服务器初始化。',
  protected_management_identity: '此账号是站点所有者或管理服务身份，不能删除。日常操作请使用单独的管理员账号。',
  last_permanent_administrator: '必须保留至少一个启用且不过期的管理员。请先设置另一位管理员，再修改此账号。',
  remote_user_inactive: '此账号已停用、到期或正在删除，无法授予远程桌面权限。',
  account_creation_pending: '此用户名或邮箱仍有待核对的创建任务，请等待后台完成清理后重试。',
  account_creation_uncertain: '身份服务未返回完整的创建结果。后台会核对并清理未完成的账号，请勿重复创建。',
}

export function requestError(code: unknown): string {
  if (typeof code !== 'string' || !code) return '请求失败'
  return messages[code.split(':', 1)[0]] || code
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
