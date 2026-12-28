const messages: Record<string, string> = {
  forbidden: '没有执行此操作的权限，请核对账号授权。',
  not_found: '目标已不存在，请刷新列表。',
  unknown_resource: '所选资源已不存在，请刷新后重新选择。',
  invalid_user: '请检查账号角色和设备、连接数限制。',
  invalid_display_name: '显示名称过长，请缩短后重试。',
  invalid_account_identity: '请检查用户名和邮箱格式。',
  internet_not_configured: '请先在服务器使用 ng bypass 配置互联网出口，再启用旁路由资源。',
  resource_outside_lan: '请修改目标地址，或先在服务器配置中添加对应的局域网网段。',
  invalid_resource: '请检查资源名称、地址段、协议和端口，地址段不能与虚拟网段重叠。',
  resource_id_mismatch: '资源标识不一致，请重新载入资源。',
  invalid_request: '请求内容无效，请检查输入。',
  request_too_large: '请求内容过大，请减少选择的项目后重试。',
  login_expired: '管理登录已到期，请重新登录。',
  remote_unavailable: '远控服务暂时不可用，请检查服务状态。',
  invalid_remote_capabilities: '远控权限无效，请保留查看权限并核对所选操作。',
  invalid_remote_scope: '会话状态筛选无效，请重新选择。',
  control_cancelled: '请求已取消，请刷新后核对结果。',
  remote_host_busy: '主机正在使用中，请稍后重试。',
  remote_host_unavailable: '主机暂时不可用，请检查共享状态。',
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
  gateway_recovering: '网关正在恢复，服务会自动重新应用访问策略。',
  gateway_unavailable: '网关暂时不可用，请检查网关服务。',
  gateway_revision_pending: '网关策略尚未同步，请检查网关并重新同步。',
  gateway_status_unavailable: '暂时无法读取网关状态，请检查网关服务。',
  invalid_session_request: '连接请求无效，请重新连接。',
  device_limit: '设备数已达上限，请移除不再使用的设备。',
  control_unavailable: '暂时无法连接身份或控制服务，请稍后重试。',
  rate_limited: '请求过于频繁，请稍后重试。',
  site_not_ready: '站点网关尚未就绪，请先完成服务器初始化。',
  protected_management_identity: '此账号是站点所有者或管理服务身份，不能删除。日常操作请使用单独的管理员账号。',
  last_permanent_administrator: '必须保留至少一个启用且不过期的管理员。请先设置另一位管理员，再修改此账号。',
  remote_user_inactive: '此账号已停用、到期或正在删除，无法授予远程桌面权限。',
}

export function requestError(code: unknown): string {
  if (typeof code !== 'string' || !code) return '请求失败'
  const key = code.split(':', 1)[0]
  return Object.hasOwn(messages, key) ? messages[key] : '操作失败，请刷新后核对结果。'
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
