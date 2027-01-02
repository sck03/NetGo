import { RemoteCapability as cap, type RemotePhase, type LiveSession, type HistorySession } from './models.generated.ts'

export { cap }
export const sessionStates: Record<RemotePhase, string> = {
  issued: '等待主机接入', confirming: '主机处理中', active: '已连接', closed: '已结束',
}
export const remotePermissions = [
  { bit: cap.view, name: '观看' }, { bit: cap.input, name: '键鼠输入' }, { bit: cap.audio, name: '音频' },
  { bit: cap.clipboard, name: '剪贴板' }, { bit: cap.upload, name: '上传' }, { bit: cap.download, name: '下载' },
]
export function permissionLabel(bits: number) {
  return remotePermissions.filter(p => (bits & p.bit) !== 0).map(p => p.name).join('、') || '无'
}

export function sessionPermissions(access: LiveSession | HistorySession) {
  const history = 'close_reason' in access
  // The host confirms the final subset at activation. An unactivated ticket
  // is never evidence that the requested permissions were granted.
  const approval = access.activated_at
    ? access.approval === 'manual' ? '现场批准' : access.approval === 'automatic' ? '自动放行' : '无记录'
    : history ? '未批准' : '尚未批准'
  return [
    ['申请', permissionLabel(access.requested_capabilities)],
    ['策略上限', permissionLabel(access.policy_capabilities)],
    ['确认策略', access.require_consent ? '必须现场确认' : '允许免确认'],
    ['主机上报', approval],
    ['激活时间', access.activated_at ? new Date(access.activated_at).toLocaleString() : '未激活'],
    [history ? '当时生效' : '生效权限', access.activated_at ? permissionLabel(access.capabilities) : '未生效'],
  ]
}

export function hostStatusLabel(status: string): string {
  return ({ ready: '主机就绪', busy: '正在使用', offline: '主机失联', disabled: '共享已关闭', vpn_disconnected: 'VPN 未连接' } as Record<string, string>)[status] ?? '状态未知'
}
const closeReasons = new Map([
  ['consent_timeout', '等待主机确认超时'],
  ['gateway_apply_failed', '网关策略下发失败'],
  ['declined', '被控端拒绝连接'], ['setup_failed', '会话初始化失败'],
  ['capture_failed', '被控端画面采集失败'], ['decoder_failed', '主控端画面解码失败'],
  ['controller_closed', '主控端结束'], ['host_closed', '被控端结束'], ['admin_stopped', '管理员停止'],
  ['host_changed', '主机共享状态变更'], ['grant_changed', '授权已变更'], ['grant_removed', '授权已撤销'],
  ['authorization_expired', '会话授权失效'], ['lease_replaced', '网络连接已被替换'],
  ['lease_removed', '网络连接已断开'], ['device_removed', '设备已移除'],
  ['resource_changed', '网络资源权限已变更'], ['account_changed', '账号权限已变更'],
  ['account_removed', '账号已删除'], ['password_changed', '账号密码已重置'],
])
export const closeReasonLabel = (reason: string) => closeReasons.get(reason) ?? '结束原因未知'
export function hostAccessLabel(requireConsent: unknown, scope: string): string {
  const consent = requireConsent === true ? '每次连接需要对方同意'
    : requireConsent === false ? '已授权连接免本机确认' : '确认方式未知'
  return consent + (scope === 'logged_in_user' ? ' · 需要已登录的桌面' : ' · 桌面运行条件未知')
}
export function remoteCapabilities(selected: number, supported: number): number {
  if (!Number.isInteger(selected) || !Number.isInteger(supported) || !(supported & cap.view)) return 0
  return (selected | cap.view) & supported & cap.all
}
