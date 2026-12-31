import assert from 'node:assert/strict'
import fs from 'node:fs'
import { createRequire } from 'node:module'
import test from 'node:test'
import vm from 'node:vm'
import ts from 'typescript'

const require = createRequire(import.meta.url)

function loadTsModule(relativePath, mocks = {}) {
  const source = fs.readFileSync(new URL(relativePath, import.meta.url), 'utf8')
  const exports = {}
  vm.runInNewContext(
    ts.transpileModule(source, {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
    }).outputText,
    {
      exports,
      window: { __TAURI_INTERNALS__: {} },
      require: (name) => mocks[name] ?? require(name),
    },
  )
  return exports
}

const { resolvePortCardState } = loadTsModule('../src/utils/portCardState.ts')

const subA = {
  id: 'prof-a',
  name: 'SubA',
  type: 'remote',
  filePath: 'a.yaml',
  autoUpdateIntervalMins: 0,
  lastUpdatedAt: 0,
  nodeCount: 2,
  enabled: true,
}

const subB = {
  id: 'prof-b',
  name: 'SubB',
  type: 'remote',
  filePath: 'b.yaml',
  autoUpdateIntervalMins: 0,
  lastUpdatedAt: 0,
  nodeCount: 2,
  enabled: true,
}

function makeInput(overrides = {}) {
  return {
    mapping: {
      id: 'port-1',
      port: 7891,
      protocol: 'mixed',
      profileId: 'prof-a',
      nodeName: 'HK-01',
      enabled: true,
      bypassCn: true,
      latency: undefined,
    },
    isDirectCard: false,
    isChainPort: false,
    isEffectiveEnabled: true,
    isEffectiveSystemProxy: false,
    isEffectiveTun: false,
    isRunning: true,
    coreStatusKnown: true,
    isOccupied: false,
    drift: undefined,
    primaryProfile: subA,
    fallbackProfile: undefined,
    fallbackStatus: undefined,
    latencies: {},
    timeoutLimit: 5000,
    ...overrides,
  }
}

test('healthy and untested primary ports report healthy without false warning', () => {
  const untested = resolvePortCardState(makeInput())
  assert.equal(untested.health, 'healthy')
  assert.equal(untested.reason, 'listening')
  assert.equal(untested.isPrimaryTimeout, false)

  const healthy = resolvePortCardState(
    makeInput({
      latencies: { '[SubA] HK-01': 42 },
      isEffectiveSystemProxy: true,
    }),
  )
  assert.equal(healthy.health, 'healthy')
  assert.equal(healthy.primaryLatency, 42)
  assert.match(healthy.cardFrameClass, /border-sky-500/)
  assert.match(healthy.cardFrameClass, /(?:^|\s)bg-card(?:\s|$)/)
})

test('timed-out primary node without fallback surfaces rose error state', () => {
  const timedOutNull = resolvePortCardState(
    makeInput({
      latencies: { '[SubA] HK-01': null },
      isEffectiveSystemProxy: true,
    }),
  )
  assert.equal(timedOutNull.health, 'error')
  assert.equal(timedOutNull.reason, 'node_timeout')
  assert.equal(timedOutNull.isPrimaryTimeout, true)
  assert.match(timedOutNull.cardFrameClass, /border-rose-500/)
  assert.match(timedOutNull.cardFrameClass, /(?:^|\s)bg-card(?:\s|$)/)
  assert.match(timedOutNull.cardFrameClass, /before:bg-rose-500/)

  const timedOutLimit = resolvePortCardState(
    makeInput({
      latencies: { '[SubA] HK-01': 5000 },
      timeoutLimit: 5000,
    }),
  )
  assert.equal(timedOutLimit.health, 'error')
  assert.equal(timedOutLimit.reason, 'node_timeout')
})

test('chain port timeout surfaces rose error state instead of green healthy', () => {
  const chainTimedOut = resolvePortCardState(
    makeInput({
      isChainPort: true,
      mapping: {
        ...makeInput().mapping,
        residentialProxyId: 'res-1',
        latency: null,
      },
      latencies: { '[SubA] HK-01': 35 },
    }),
  )
  assert.equal(chainTimedOut.health, 'error')
  assert.equal(chainTimedOut.reason, 'node_timeout')
  assert.equal(chainTimedOut.primaryLatency, null)
  assert.equal(chainTimedOut.isPrimaryTimeout, true)
})

test('auto-fallback degrades to amber when backup is healthy and escalates to rose when both time out', () => {
  const baseMapping = {
    ...makeInput().mapping,
    fallbackProfileId: 'prof-b',
    fallbackNodeName: 'SG-01',
  }
  const fbStatus = {
    mappingId: 'port-1',
    port: 7891,
    primaryNode: 'HK-01',
    fallbackNode: 'SG-01',
    activeNode: 'SG-01',
    isFallbackActive: true,
    manualFallback: false,
    primaryLatency: null,
    fallbackLatency: 65,
  }

  const degraded = resolvePortCardState(
    makeInput({
      mapping: baseMapping,
      fallbackProfile: subB,
      fallbackStatus: fbStatus,
      latencies: { '[SubA] HK-01': null, '[SubB] SG-01': 65 },
    }),
  )
  assert.equal(degraded.health, 'degraded')
  assert.equal(degraded.reason, 'auto_fallback')
  assert.match(degraded.cardFrameClass, /border-amber-500/)
  assert.match(degraded.cardFrameClass, /(?:^|\s)bg-card(?:\s|$)/)
  assert.match(degraded.cardFrameClass, /before:bg-amber-500/)

  const bothDown = resolvePortCardState(
    makeInput({
      mapping: baseMapping,
      fallbackProfile: subB,
      fallbackStatus: { ...fbStatus, fallbackLatency: null },
      latencies: { '[SubA] HK-01': null, '[SubB] SG-01': null },
    }),
  )
  assert.equal(bothDown.health, 'error')
  assert.equal(bothDown.reason, 'both_timeout')
  assert.match(bothDown.cardFrameClass, /border-rose-500/)

  // Primary profile disabled while enabled fallback is actively carrying traffic -> amber degraded, NOT red error
  const primaryDisabledFallbackHealthy = resolvePortCardState(
    makeInput({
      mapping: baseMapping,
      primaryProfile: { ...subA, enabled: false },
      fallbackProfile: subB,
      fallbackStatus: { ...fbStatus, fallbackLatency: 323 },
      latencies: { '[SubA] HK-01': null, '[SubB] SG-01': 323 },
    }),
  )
  assert.equal(primaryDisabledFallbackHealthy.health, 'degraded')
  assert.equal(primaryDisabledFallbackHealthy.reason, 'auto_fallback')
  assert.match(
    primaryDisabledFallbackHealthy.cardFrameClass,
    /border-amber-500/,
  )

  // Drifted primary with active healthy fallback -> amber degraded, NOT red error
  const driftedWithFallback = resolvePortCardState(
    makeInput({
      mapping: baseMapping,
      fallbackProfile: subB,
      fallbackStatus: { ...fbStatus, fallbackLatency: 323 },
      drift: {
        mappingId: 'port-1',
        port: 7891,
        nodeName: 'HK-01',
        profileId: 'prof-a',
        status: 'node_missing',
        fallbackAction: 'FALLBACK:SG-01',
        message: 'degraded to fallback',
      },
      latencies: { '[SubA] HK-01': null, '[SubB] SG-01': 323 },
    }),
  )
  assert.equal(driftedWithFallback.health, 'degraded')
  assert.equal(driftedWithFallback.reason, 'auto_fallback')
  assert.match(driftedWithFallback.cardFrameClass, /border-amber-500/)

  // Primary timed out with no fallbackStatus yet (e.g. right after saving a new dead primary)
  // but fallback has a confirmed healthy latency -> amber degraded, NOT flashing rose error
  const pendingFallbackSwitch = resolvePortCardState(
    makeInput({
      mapping: baseMapping,
      fallbackProfile: subB,
      fallbackStatus: undefined,
      latencies: { '[SubA] HK-01': null, '[SubB] SG-01': 65 },
    }),
  )
  assert.equal(pendingFallbackSwitch.health, 'degraded')
  assert.equal(pendingFallbackSwitch.reason, 'auto_fallback')
  assert.equal(pendingFallbackSwitch.isAutoFallbackActive, false)
  assert.match(pendingFallbackSwitch.cardFrameClass, /border-amber-500/)

  // Unknown fallback latency must NOT optimistically show amber fallback
  const unknownFallbackLatency = resolvePortCardState(
    makeInput({
      mapping: baseMapping,
      fallbackProfile: subB,
      fallbackStatus: undefined,
      latencies: { '[SubA] HK-01': null },
    }),
  )
  assert.equal(unknownFallbackLatency.health, 'error')
  assert.equal(unknownFallbackLatency.reason, 'node_timeout')

  // Disabled fallback profile with healthy cached latency must still surface error
  const disabledFallback = resolvePortCardState(
    makeInput({
      mapping: baseMapping,
      fallbackProfile: { ...subB, enabled: false },
      fallbackStatus: undefined,
      latencies: { '[SubA] HK-01': null, '[SubB] SG-01': 65 },
    }),
  )
  assert.equal(disabledFallback.health, 'error')
  assert.equal(disabledFallback.reason, 'node_timeout')

  // Stale fallbackStatus from previous primary node must NOT keep newly-healthy primary in amber fallback
  const switchedToHealthyPrimary = resolvePortCardState(
    makeInput({
      mapping: { ...baseMapping, nodeName: 'HK-02' },
      fallbackProfile: subB,
      fallbackStatus: {
        ...fbStatus,
        primaryNode: 'HK-01',
        isFallbackActive: true,
      },
      latencies: {
        '[SubA] HK-01': null,
        '[SubA] HK-02': 45,
        '[SubB] SG-01': 65,
      },
    }),
  )
  assert.equal(switchedToHealthyPrimary.health, 'healthy')
  assert.equal(switchedToHealthyPrimary.reason, 'listening')
  assert.equal(switchedToHealthyPrimary.isAutoFallbackActive, false)
})

test('manual fallback reflects fallback node health rather than primary node timeout', () => {
  const mapping = {
    ...makeInput().mapping,
    fallbackProfileId: 'prof-b',
    fallbackNodeName: 'SG-01',
    manualFallback: true,
  }
  const lockedHealthy = resolvePortCardState(
    makeInput({
      mapping,
      fallbackProfile: subB,
      latencies: { '[SubA] HK-01': null, '[SubB] SG-01': 55 },
    }),
  )
  assert.equal(lockedHealthy.health, 'healthy')
  assert.equal(lockedHealthy.reason, 'listening')

  const lockedTimeout = resolvePortCardState(
    makeInput({
      mapping,
      fallbackProfile: subB,
      latencies: { '[SubA] HK-01': 40, '[SubB] SG-01': null },
    }),
  )
  assert.equal(lockedTimeout.health, 'error')
  assert.equal(lockedTimeout.reason, 'node_timeout')
})

test('bare node latency from another profile never overrides namespaced primary latency', () => {
  const state = resolvePortCardState(
    makeInput({
      mapping: { ...makeInput().mapping, latency: 48 },
      latencies: {
        'HK-01': null,
        '[SubB] HK-01': null,
      },
    }),
  )
  assert.equal(state.primaryLatency, 48)
  assert.equal(state.health, 'healthy')
})

test('strict priority ordering resolves disabled, stopped, occupied, drifted, profile disabled, and standby', () => {
  const disabledState = resolvePortCardState(
    makeInput({ isEffectiveEnabled: false, isOccupied: true }),
  )
  assert.equal(disabledState.health, 'disabled')
  assert.match(disabledState.cardFrameClass, /(?:^|\s)bg-card(?:\s|$)/)
  assert.doesNotMatch(disabledState.cardFrameClass, /(?:^|\s)opacity-\d+/)

  const coreStoppedState = resolvePortCardState(
    makeInput({ isRunning: false, isOccupied: true }),
  )
  assert.equal(coreStoppedState.health, 'core_stopped')
  assert.match(coreStoppedState.cardFrameClass, /(?:^|\s)bg-card(?:\s|$)/)
  assert.doesNotMatch(coreStoppedState.cardFrameClass, /amber-|rose-|before:/)

  const tunState = resolvePortCardState(makeInput({ isEffectiveTun: true }))
  assert.equal(tunState.health, 'healthy')
  assert.match(tunState.cardFrameClass, /(?:^|\s)bg-card(?:\s|$)/)
  assert.match(tunState.cardFrameClass, /border-purple-500/)
  assert.equal(
    resolvePortCardState(
      makeInput({
        isOccupied: true,
        drift: {
          mappingId: 'port-1',
          port: 7891,
          nodeName: 'HK-01',
          profileId: 'prof-a',
          status: 'node_missing',
          message: 'missing',
        },
      }),
    ).reason,
    'occupied',
  )
  assert.equal(
    resolvePortCardState(
      makeInput({
        drift: {
          mappingId: 'port-1',
          port: 7891,
          nodeName: 'HK-01',
          profileId: 'prof-a',
          status: 'node_missing',
          message: 'missing',
        },
      }),
    ).reason,
    'drifted',
  )
  assert.equal(
    resolvePortCardState(
      makeInput({
        primaryProfile: { ...subA, enabled: false },
      }),
    ).reason,
    'active_profile_disabled',
  )
  assert.equal(
    resolvePortCardState(
      makeInput({
        mapping: {
          ...makeInput().mapping,
          fallbackProfileId: 'prof-b',
          fallbackNodeName: 'SG-01',
        },
        fallbackProfile: { ...subB, enabled: false },
        latencies: { '[SubA] HK-01': 40 },
      }),
    ).reason,
    'standby_profile_disabled',
  )
})

test('testPortDelay syncs namespaced latency cache and clears stale auto-fallback without extra polling', async () => {
  let fallbackCalls = 0
  const { createPortSlice } = loadTsModule('../src/stores/portSlice.ts', {
    '../services/tauri': {
      isCoreNotRunningError: () => false,
      testPortMappingDelay: async () => 52,
      getPortFallbackStatuses: async () => {
        fallbackCalls += 1
        return []
      },
      togglePortMapping: async (id, enabled) => ({
        id,
        port: 7891,
        protocol: 'mixed',
        profileId: 'prof-a',
        nodeName: 'HK-01',
        fallbackProfileId: 'prof-b',
        fallbackNodeName: 'SG-01',
        enabled,
        bypassCn: true,
      }),
      getOccupiedPorts: async () => [],
    },
  })

  let state = {
    profiles: [subA, subB],
    latencies: { '[SubA] HK-01': null },
  }
  const set = (update) => {
    state = {
      ...state,
      ...(typeof update === 'function' ? update(state) : update),
    }
  }
  const get = () => state
  state = { ...state, ...createPortSlice(set, get, {}) }
  state.portMappings = [
    {
      id: 'port-1',
      port: 7891,
      protocol: 'mixed',
      profileId: 'prof-a',
      nodeName: 'HK-01',
      fallbackProfileId: 'prof-b',
      fallbackNodeName: 'SG-01',
      enabled: true,
      bypassCn: true,
      latency: null,
    },
  ]
  state.fallbackStatuses = {
    'port-1': {
      mappingId: 'port-1',
      port: 7891,
      primaryNode: 'HK-01',
      fallbackNode: 'SG-01',
      activeNode: 'SG-01',
      isFallbackActive: true,
      manualFallback: false,
      primaryLatency: null,
      fallbackLatency: 65,
    },
  }

  const latency = await state.testPortDelay('port-1')
  assert.equal(latency, 52)
  assert.equal(fallbackCalls, 0)
  assert.equal(state.portMappings[0].latency, 52)
  assert.equal(state.latencies['[SubA] HK-01'], 52)
  assert.equal(state.fallbackStatuses['port-1'].isFallbackActive, false)
  assert.equal(state.fallbackStatuses['port-1'].primaryLatency, 52)

  // Disabling a port clears stale fallback status entries
  await state.togglePortMapping('port-1', false)
  assert.equal(state.fallbackStatuses['port-1'], undefined)
})
