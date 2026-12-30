import type {
  PortDriftReport,
  PortFallbackStatus,
  PortMapping,
  ProfileItem,
} from '../types'

export type PortCardHealth =
  | 'disabled'
  | 'core_stopped'
  | 'error'
  | 'degraded'
  | 'healthy'

export type PortCardHealthReason =
  | 'disabled'
  | 'core_stopped'
  | 'occupied'
  | 'drifted'
  | 'active_profile_disabled'
  | 'node_timeout'
  | 'both_timeout'
  | 'auto_fallback'
  | 'standby_profile_disabled'
  | 'listening'

export interface PortCardStateInput {
  mapping: PortMapping
  isDirectCard: boolean
  isChainPort: boolean
  isEffectiveEnabled: boolean
  isEffectiveSystemProxy: boolean
  isEffectiveTun: boolean
  isRunning: boolean
  coreStatusKnown: boolean
  isOccupied: boolean
  drift?: PortDriftReport
  primaryProfile?: ProfileItem
  fallbackProfile?: ProfileItem
  fallbackStatus?: PortFallbackStatus
  latencies: Record<string, number | null>
  timeoutLimit: number
}

export interface PortCardState {
  health: PortCardHealth
  reason: PortCardHealthReason
  primaryNodeKey: string
  fallbackNodeKey: string
  primaryLatency: number | null | undefined
  fallbackLatency: number | null | undefined
  hasFallback: boolean
  isManualFallback: boolean
  isAutoFallbackActive: boolean
  isDrifted: boolean
  isPrimaryTimeout: boolean
  isFallbackTimeout: boolean
  disabledProfileName: string | null
  standbyDisabledProfileName: string | null
  cardFrameClass: string
}

export function buildNodeRuntimeKey(
  profileName: string | undefined,
  nodeName: string,
): string {
  return profileName ? `[${profileName}] ${nodeName}` : nodeName
}

export function isLatencyTimedOut(
  latency: number | null | undefined,
  timeoutLimit: number,
): boolean {
  return (
    latency === null ||
    (typeof latency === 'number' && timeoutLimit > 0 && latency >= timeoutLimit)
  )
}

/**
 * Resolves a single authoritative primary latency without letting an
 * unnamespaced node entry from another profile clobber a namespaced profile.
 */
function resolvePrimaryLatency(
  mapping: PortMapping,
  isDirectCard: boolean,
  isChainPort: boolean,
  primaryProfile: ProfileItem | undefined,
  primaryNodeKey: string,
  latencies: Record<string, number | null>,
): number | null | undefined {
  if (isDirectCard) return undefined
  if (isChainPort) return mapping.latency
  if (primaryNodeKey in latencies && latencies[primaryNodeKey] !== undefined) {
    return latencies[primaryNodeKey]
  }
  if (mapping.latency !== undefined) {
    return mapping.latency
  }
  if (
    !primaryProfile &&
    mapping.nodeName in latencies &&
    latencies[mapping.nodeName] !== undefined
  ) {
    return latencies[mapping.nodeName]
  }
  return undefined
}

function resolveFallbackLatency(
  mapping: PortMapping,
  fallbackProfile: ProfileItem | undefined,
  fallbackNodeKey: string,
  fallbackStatus: PortFallbackStatus | undefined,
  latencies: Record<string, number | null>,
): number | null | undefined {
  if (!mapping.fallbackNodeName) return undefined
  if (
    fallbackNodeKey in latencies &&
    latencies[fallbackNodeKey] !== undefined
  ) {
    return latencies[fallbackNodeKey]
  }
  if (fallbackStatus?.fallbackLatency !== undefined) {
    return fallbackStatus.fallbackLatency
  }
  if (
    !fallbackProfile &&
    mapping.fallbackNodeName in latencies &&
    latencies[mapping.fallbackNodeName] !== undefined
  ) {
    return latencies[mapping.fallbackNodeName]
  }
  return undefined
}

const CARD_LEFT_STRIPE_BASE =
  "before:content-[''] before:pointer-events-none before:absolute before:left-0 before:top-2.5 before:bottom-2.5 before:w-[3px] before:rounded-r-full"

// Keep standalone `bg-card` on every state so `[data-acrylic="true"] .bg-card` preserves frosted blur.
function resolveCardFrameClass(
  health: PortCardHealth,
  isEffectiveTun: boolean,
  isEffectiveSystemProxy: boolean,
): string {
  switch (health) {
    case 'disabled':
      return 'bg-card border-primary/20 hover:border-primary/40 opacity-70'
    case 'core_stopped':
      return 'bg-card border-border hover:border-primary/40'
    case 'error':
      return `bg-card border-rose-500/45 hover:border-rose-500/70 ${CARD_LEFT_STRIPE_BASE} before:bg-rose-500`
    case 'degraded':
      return `bg-card border-amber-500/45 hover:border-amber-500/70 ${CARD_LEFT_STRIPE_BASE} before:bg-amber-500`
    case 'healthy':
      if (isEffectiveTun) {
        return 'bg-card border-purple-500/70 ring-1 ring-purple-500/30 hover:border-purple-500/90'
      }
      if (isEffectiveSystemProxy) {
        return 'bg-card border-sky-500/70 ring-1 ring-sky-500/30 hover:border-sky-500/90'
      }
      return 'bg-card border-border hover:border-primary/40'
  }
}

/**
 * Single deterministic state machine for every port card.
 * Card border, header indicator, and status tooltip all derive from `health` + `reason`,
 * eliminating contradictory visual states (e.g. green dot on timed-out or drifted cards).
 */
export function resolvePortCardState(input: PortCardStateInput): PortCardState {
  const {
    mapping,
    isDirectCard,
    isChainPort,
    isEffectiveEnabled,
    isEffectiveSystemProxy,
    isEffectiveTun,
    isRunning,
    coreStatusKnown,
    isOccupied,
    drift,
    primaryProfile,
    fallbackProfile,
    fallbackStatus,
    latencies,
    timeoutLimit,
  } = input

  const primaryNodeKey = buildNodeRuntimeKey(
    primaryProfile?.name,
    mapping.nodeName,
  )
  const hasFallback =
    !isDirectCard && !isChainPort && Boolean(mapping.fallbackNodeName)
  const effectiveFbProfile = fallbackProfile ?? primaryProfile
  const fallbackNodeKey =
    hasFallback && mapping.fallbackNodeName
      ? buildNodeRuntimeKey(effectiveFbProfile?.name, mapping.fallbackNodeName)
      : ''

  const matchingFallbackStatus =
    fallbackStatus &&
    fallbackStatus.port === mapping.port &&
    fallbackStatus.primaryNode === mapping.nodeName &&
    fallbackStatus.fallbackNode === mapping.fallbackNodeName
      ? fallbackStatus
      : undefined
  const isManualFallback = hasFallback && Boolean(mapping.manualFallback)
  const isAutoFallbackActive =
    hasFallback &&
    !isManualFallback &&
    Boolean(
      matchingFallbackStatus?.isFallbackActive &&
        !matchingFallbackStatus?.manualFallback,
    )

  const primaryLatency = resolvePrimaryLatency(
    mapping,
    isDirectCard,
    isChainPort,
    primaryProfile,
    primaryNodeKey,
    latencies,
  )
  const fallbackLatency = resolveFallbackLatency(
    mapping,
    effectiveFbProfile,
    fallbackNodeKey,
    matchingFallbackStatus,
    latencies,
  )

  const isDrifted = Boolean(drift && drift.status !== 'healthy')
  const isPrimaryTimeout =
    !isDirectCard &&
    (isLatencyTimedOut(primaryLatency, timeoutLimit) ||
      (isAutoFallbackActive && primaryLatency === undefined))
  const isFallbackTimeout =
    hasFallback && isLatencyTimedOut(fallbackLatency, timeoutLimit)
  const isFallbackKnownHealthy =
    hasFallback && typeof fallbackLatency === 'number' && !isFallbackTimeout

  const primaryDisabled =
    primaryProfile && !primaryProfile.enabled ? primaryProfile : null
  const fallbackDisabled =
    hasFallback && effectiveFbProfile && !effectiveFbProfile.enabled
      ? effectiveFbProfile
      : null
  const usingFallback = isManualFallback || isAutoFallbackActive
  const activeDisabledProfile = usingFallback
    ? fallbackDisabled
    : primaryDisabled
  const standbyDisabledProfile = usingFallback
    ? isManualFallback
      ? primaryDisabled
      : null
    : fallbackDisabled
  const isDriftedWithHealthyFallback =
    isDrifted &&
    hasFallback &&
    Boolean(drift?.fallbackAction?.startsWith('FALLBACK:')) &&
    !fallbackDisabled &&
    !isFallbackTimeout

  let health: PortCardHealth = 'healthy'
  let reason: PortCardHealthReason = 'listening'

  if (!isEffectiveEnabled) {
    health = 'disabled'
    reason = 'disabled'
  } else if (coreStatusKnown && !isRunning) {
    health = 'core_stopped'
    reason = 'core_stopped'
  } else if (isRunning && isOccupied) {
    health = 'error'
    reason = 'occupied'
  } else if (!isDirectCard && isDrifted && !isDriftedWithHealthyFallback) {
    health = 'error'
    reason = 'drifted'
  } else if (!isDirectCard && activeDisabledProfile) {
    health = 'error'
    reason = 'active_profile_disabled'
  } else if (
    !isDirectCard &&
    isRunning &&
    (isAutoFallbackActive || isDriftedWithHealthyFallback)
  ) {
    if (isFallbackTimeout) {
      health = 'error'
      reason = 'both_timeout'
    } else {
      health = 'degraded'
      reason = 'auto_fallback'
    }
  } else if (!isDirectCard && isRunning && isManualFallback) {
    if (isFallbackTimeout) {
      health = 'error'
      reason = 'node_timeout'
    } else if (standbyDisabledProfile) {
      health = 'degraded'
      reason = 'standby_profile_disabled'
    } else {
      health = 'healthy'
      reason = 'listening'
    }
  } else if (!isDirectCard && isRunning && isPrimaryTimeout) {
    if (isFallbackKnownHealthy && !fallbackDisabled) {
      health = 'degraded'
      reason = 'auto_fallback'
    } else {
      health = 'error'
      reason =
        hasFallback && isFallbackTimeout ? 'both_timeout' : 'node_timeout'
    }
  } else if (!isDirectCard && standbyDisabledProfile) {
    health = 'degraded'
    reason = 'standby_profile_disabled'
  } else {
    health = 'healthy'
    reason = 'listening'
  }

  return {
    health,
    reason,
    primaryNodeKey,
    fallbackNodeKey,
    primaryLatency,
    fallbackLatency,
    hasFallback,
    isManualFallback,
    isAutoFallbackActive,
    isDrifted,
    isPrimaryTimeout,
    isFallbackTimeout,
    disabledProfileName: activeDisabledProfile?.name ?? null,
    standbyDisabledProfileName: standbyDisabledProfile?.name ?? null,
    cardFrameClass: resolveCardFrameClass(
      health,
      isEffectiveTun,
      isEffectiveSystemProxy,
    ),
  }
}
