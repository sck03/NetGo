import { maxTrackedAuthFailures } from './models.generated.ts'

export function residentMemory(bytes: number | null) {
  return bytes === null ? '暂无采样' : Math.round(bytes / 2 ** 20) + ' MiB'
}

export function authFailures(count: number) {
  return count >= maxTrackedAuthFailures ? '至少 ' + count : String(count)
}
