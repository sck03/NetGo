import { computed, ref, watch } from 'vue'

export const sections = {
  overview: { label: '站点概览', icon: 'M3 3h7v10H3z M14 3h7v6h-7z M3 17h7v4H3z M14 13h7v8h-7z' },
  users: { label: '账号与权限', icon: 'M15 21v-2a4 4 0 0 0-4-4H7a4 4 0 0 0-4 4v2 M13 7a4 4 0 1 1-8 0 4 4 0 1 1 8 0 M17 4a4 4 0 0 1 0 7 M18 15q3 1 3 5' },
  sessions: { label: '设备与会话', icon: 'M9 17H3V4h15v4 M5 21h4 M13 11h8v10h-8z M17 18h.1' },
  resources: { label: '网络与路由', icon: 'M9 3h6v6H9z M3 16h6v5H3z M15 16h6v5h-6z M12 9v4 M6 16v-3h12v3' },
  remote: { label: '远程桌面', icon: 'M2 4h20v13H2z M12 17v4 M7 21h10 M8 13l4-5 4 5' },
  diagnostics: { label: '诊断与审计', icon: 'M2 12h5l3-9 4 18 3-9h5' },
} as const
export type Page = keyof typeof sections
export const descriptions: Record<Page, string> = {
  overview: '掌握网络状态，快速进入常用管理任务。',
  users: '管理账号、资源范围与访问权限。',
  sessions: '查看已登记设备与当前网络连接。',
  resources: '配置可访问的网络、资源与路由。',
  remote: '集中管理共享电脑、访问授权与远控会话。',
  diagnostics: '定位运行问题，核对操作记录。',
}
export type Destination = Page | 'devices' | 'live'

// Overview counters can open a specific list within a top-level page.
export function useNavigation() {
  const destination = ref<Destination>('overview')
  const heading = ref<HTMLElement | null>(null)
  const page = computed<Page>({
    get() {
      if (destination.value === 'devices') return 'sessions'
      if (destination.value === 'live') return 'remote'
      return destination.value
    },
    set(value) { destination.value = value },
  })
  watch(page, () => {
    if (!heading.value) return
    window.scrollTo(0, 0)
    heading.value.focus({ preventScroll: true })
  }, { flush: 'post' })
  return { page, destination, heading }
}

export const groups: { title: string; pages: Page[] }[] = [
  { title: '', pages: ['overview'] },
  { title: '访问管理', pages: ['users', 'sessions', 'resources'] },
  { title: '远程协作', pages: ['remote'] },
  { title: '系统运维', pages: ['diagnostics'] },
]
