export const FALLBACK_MIHOMO_VERSION = '1.19.23'

export const SUBSCRIPTION_UA_PRESETS = [
  'clash-verge/v2.4.2',
  'FlClash/v0.9.7',
] as const

function extractMihomoSemver(raw: string): string | null {
  for (const token of raw.split(/\s+/)) {
    const stripped = token.replace(/^[vV]+/, '')
    const parts = stripped.split('.')
    if (
      parts.length >= 2 &&
      parts.length <= 3 &&
      parts.every((part) => /^\d+$/.test(part))
    ) {
      return stripped
    }
  }
  return null
}

/**
 * Mirrors backend `build_default_subscription_user_agent`:
 * `clash.meta/v<kernel_version>`, falling back to `FALLBACK_MIHOMO_VERSION`.
 */
export function buildDefaultSubscriptionUserAgent(
  kernelVersion?: string | null,
): string {
  const ver =
    (kernelVersion ? extractMihomoSemver(kernelVersion) : null) ??
    FALLBACK_MIHOMO_VERSION
  return `clash.meta/v${ver}`
}

export function resolveEffectiveGlobalUserAgent(
  globalUserAgent?: string | null,
  kernelVersion?: string | null,
): string {
  const trimmed = globalUserAgent?.trim()
  if (trimmed) return trimmed
  return buildDefaultSubscriptionUserAgent(kernelVersion)
}

export interface IntervalOption {
  value: number
  label: string
}

export const PROFILE_INTERVAL_OPTIONS: IntervalOption[] = [
  { value: 0, label: '不自动更新（仅手动刷新）' },
  { value: 30, label: '每 30 分钟自动更新' },
  { value: 60, label: '每 1 小时自动更新' },
  { value: 180, label: '每 3 小时自动更新' },
  { value: 360, label: '每 6 小时自动更新' },
  { value: 720, label: '每 12 小时自动更新' },
  { value: 1440, label: '每 1 天自动更新' },
  { value: 4320, label: '每 3 天自动更新' },
  { value: 10080, label: '每 7 天自动更新' },
  { value: 43200, label: '每 30 天自动更新' },
]
