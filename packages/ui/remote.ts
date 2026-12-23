import { RemoteCapability as cap } from './models.generated.ts'

export const remotePermissions = [
  { bit: cap.view, name: '观看' }, { bit: cap.input, name: '键鼠输入' }, { bit: cap.audio, name: '音频' },
  { bit: cap.clipboard, name: '剪贴板' }, { bit: cap.upload, name: '上传' }, { bit: cap.download, name: '下载' },
]
export function hostStatusLabel(status: string): string {
  return ({ ready: '主机就绪', busy: '正在使用', offline: '主机失联', disabled: '共享已关闭', vpn_offline: 'VPN 未连接' } as Record<string, string>)[status] ?? '状态未知'
}
export function hostAccessLabel(requireConsent: unknown, scope: string): string {
  const consent = requireConsent === true ? '每次连接需要对方同意'
    : requireConsent === false ? '已授权连接免本机确认' : '确认方式未知'
  return consent + (scope === 'user_session' ? ' · 需要已登录的桌面' : ' · 桌面运行条件未知')
}
export function remoteCapabilities(selected: number, supported: number): number {
  if (!Number.isInteger(selected) || !Number.isInteger(supported) || !(supported & cap.view)) return 0
  return (selected | cap.view) & supported & cap.all
}
