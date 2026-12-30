import {
  type InvokeArgs,
  type InvokeOptions,
  invoke as tauriInvoke,
} from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { open as openDialog } from '@tauri-apps/plugin-dialog'
import { t } from '../i18n'
import type {
  AppConfig,
  AppStatus,
  AppUpdateCheckResult,
  AppUpdateInstallResult,
  AutoUpdateEventPayload,
  AutoUpdaterStatus,
  AvailabilityWeights,
  CliStatus,
  ConnectionSnapshot,
  CoreStatus,
  DirectEgressInfo,
  DownloadSpeedTestResult,
  EnvProxyStatus,
  InboundProtocol,
  KernelUpdateCheckResult,
  KernelUpgradeResult,
  LanIpInfo,
  MrsRulesInfo,
  NodeAnalyticsDashboard,
  NodeIpQualityReport,
  NodeLatencyResult,
  NodeMediaUnlockReport,
  PortDriftReport,
  PortFallbackStatus,
  PortMapping,
  PortProcessUsageItem,
  ProfileItem,
  ProxyNode,
  ResidentialProxyTestResult,
  SniffedAccessLogEntry,
  SystemNetworkStatus,
  SystemProxyStatus,
  TunStatus,
  UwpAppInfo,
  UwpLoopbackStats,
} from '../types'

class CommandError extends Error {
  constructor(
    message: string,
    readonly code: string,
  ) {
    super(message)
    this.name = 'CommandError'
  }
}

export function isCoreNotRunningError(error: unknown): boolean {
  return error instanceof CommandError && error.code === 'CORE_NOT_RUNNING'
}

async function invoke<T>(
  command: string,
  args?: InvokeArgs,
  options?: InvokeOptions,
): Promise<T> {
  try {
    return await tauriInvoke<T>(command, args, options)
  } catch (error) {
    if (
      typeof error === 'object' &&
      error !== null &&
      'code' in error &&
      'message' in error &&
      typeof error.code === 'string' &&
      typeof error.message === 'string'
    ) {
      throw new CommandError(error.message, error.code)
    }
    throw error
  }
}

function isTauriEnvironment(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
}

/**
 * Some features (residential exit management, chain egress probing) require
 * real backend persistence or kernel access and must not fake success in a
 * plain browser preview.
 */
export function isDesktopEnvironment(): boolean {
  return isTauriEnvironment()
}

type MockApiModule = typeof import('./tauriMock')

async function loadMock() {
  const mod: MockApiModule = await import('./tauriMock')
  return mod.mockApi
}

async function invokeOrMock<T>(
  command: string,
  fallback: (mock: MockApiModule['mockApi']) => T | Promise<T>,
  args?: InvokeArgs,
): Promise<T> {
  if (!isTauriEnvironment()) {
    return fallback(await loadMock())
  }
  return invoke<T>(command, args)
}

async function invokeOrValue<T>(
  command: string,
  fallbackValue: T,
  args?: InvokeArgs,
): Promise<T> {
  if (!isTauriEnvironment()) {
    return fallbackValue
  }
  return invoke<T>(command, args)
}

async function invokeDesktopOnly<T>(
  command: string,
  errorMessage: string | (() => string),
  args?: InvokeArgs,
): Promise<T> {
  if (!isTauriEnvironment()) {
    throw new Error(
      typeof errorMessage === 'function' ? errorMessage() : errorMessage,
    )
  }
  return invoke<T>(command, args)
}

export const getAppStatus = (): Promise<AppStatus> =>
  invokeOrMock('get_app_status', (m) => m.getAppStatus())

export const getCoreStatus = (): Promise<CoreStatus> =>
  invokeOrMock('get_core_status', (m) => m.getCoreStatus())

export const startCore = (): Promise<CoreStatus> =>
  invokeOrMock('start_core', (m) => m.getCoreStatus())

export const stopCore = (): Promise<void> =>
  invokeOrValue('stop_core', undefined)

export const restartCore = (): Promise<CoreStatus> =>
  invokeOrMock('restart_core', (m) => m.getCoreStatus())

export const checkPortAvailable = (
  port: number,
  excludeMappingId?: string,
): Promise<boolean> =>
  invokeOrValue('check_port_available', true, {
    port,
    excludeMappingId: excludeMappingId || null,
  })

export const getNextAvailablePort = (
  startPort?: number,
  excludeMappingId?: string,
): Promise<number> =>
  invokeOrValue('get_next_available_port', startPort || 7891, {
    startPort: startPort || null,
    excludeMappingId: excludeMappingId || null,
  })

export const getConfig = (): Promise<AppConfig> =>
  invokeOrMock('get_config', (m) => m.getConfig())

export const saveConfig = (config: AppConfig): Promise<void> =>
  invokeOrValue('save_config', undefined, { config })

// ----------------------------------------------------------------------------
// Port Mapping Management API
// ----------------------------------------------------------------------------

export const getPortMappings = (): Promise<PortMapping[]> =>
  invokeOrValue('get_port_mappings', [])

export const getOccupiedPorts = (): Promise<number[]> =>
  invokeOrValue('get_occupied_ports', [])

export const savePortMapping = (mapping: PortMapping): Promise<PortMapping> =>
  invokeOrMock('save_port_mapping', (m) => m.savePortMapping(mapping), {
    mapping,
  })

export const deletePortMapping = (id: string): Promise<void> =>
  invokeOrValue('delete_port_mapping', undefined, { id })

export const togglePortMapping = (
  id: string,
  enabled: boolean,
): Promise<PortMapping> =>
  invokeOrMock('toggle_port_mapping', (m) => m.togglePortMapping(id, enabled), {
    id,
    enabled,
  })

export const toggleManualFallback = (
  id: string,
  manualFallback: boolean,
): Promise<PortMapping> =>
  invokeOrMock(
    'toggle_manual_fallback',
    (m) => m.toggleManualFallback(id, manualFallback),
    { id, manualFallback },
  )

export const togglePortAutoHeal = (
  id: string,
  autoHeal: boolean,
): Promise<PortMapping> =>
  invokeOrMock(
    'toggle_port_auto_heal',
    (m) => m.togglePortAutoHeal(id, autoHeal),
    { id, autoHeal },
  )

export const swapPortFallback = (id: string): Promise<PortMapping> =>
  invokeOrMock('swap_port_fallback', (m) => m.swapPortFallback(id), { id })

export const swapPortMappingPorts = (
  firstId: string,
  secondId: string,
): Promise<PortMapping[]> =>
  invokeOrValue('swap_port_mapping_ports', [], { firstId, secondId })

export const testPortFallbackDelay = (
  id: string,
  testUrl?: string,
  timeoutMs?: number,
): Promise<number> =>
  invokeOrMock('test_port_fallback_delay', (m) => m.simulateLatency(), {
    id,
    testUrl: testUrl || null,
    timeoutMs: timeoutMs || null,
  })

export const queryDirectEgressInfo = (
  port?: number | null,
  timeoutMs?: number | null,
): Promise<DirectEgressInfo> =>
  invokeOrMock('query_direct_egress_info', (m) => m.queryDirectEgressInfo(), {
    port: port ?? null,
    timeoutMs: timeoutMs ?? null,
  })

/**
 * Probe egress through a real local listener using the listener's own protocol.
 * Required for chain ports and SOCKS5-only listeners, which cannot be reached
 * through the HTTP-proxy based queryDirectEgressInfo.
 */
export const queryPortEgressInfo = (
  port: number,
  protocol: InboundProtocol,
  timeoutMs?: number | null,
): Promise<DirectEgressInfo> =>
  invokeDesktopOnly(
    'query_port_egress_info',
    () => t('errors.chainEgressDesktopOnly'),
    {
      port,
      protocol,
      timeoutMs: timeoutMs ?? null,
    },
  )

/**
 * Probe IP quality (CleanIP + IPPure) through a real local listener using its
 * actual inbound protocol (supports HTTP, SOCKS5-only, Mixed, and proxy chains).
 */
export const queryPortIpQuality = (
  port: number,
  protocol: InboundProtocol,
  timeoutMs?: number | null,
): Promise<NodeIpQualityReport> =>
  invokeDesktopOnly(
    'query_port_ip_quality',
    () => t('errors.chainEgressDesktopOnly'),
    {
      port,
      protocol,
      timeoutMs: timeoutMs ?? null,
    },
  )

export const retryPortIpQualitySource = (
  port: number,
  protocol: InboundProtocol,
  source: 'cleanip' | 'ippure',
  existingReport: NodeIpQualityReport,
  timeoutMs?: number | null,
): Promise<NodeIpQualityReport> =>
  invokeOrValue('retry_port_ip_quality_source', existingReport, {
    port,
    protocol,
    source,
    existingReport,
    timeoutMs: timeoutMs ?? null,
  })

export const queryPortMediaUnlock = (
  port: number,
  protocol: InboundProtocol,
  timeoutMs?: number | null,
): Promise<NodeMediaUnlockReport> =>
  invokeDesktopOnly(
    'query_port_media_unlock',
    () => t('errors.chainEgressDesktopOnly'),
    {
      port,
      protocol,
      timeoutMs: timeoutMs ?? null,
    },
  )

export const testNodeDownloadSpeed = (
  nodeName: string,
  profileId?: string | null,
  source?: string | null,
  maxBytes?: number | null,
  maxDurationMs?: number | null,
): Promise<DownloadSpeedTestResult> =>
  invokeDesktopOnly(
    'test_node_download_speed',
    () => t('errors.chainEgressDesktopOnly'),
    {
      nodeName,
      profileId: profileId ?? null,
      source: source ?? null,
      maxBytes: maxBytes ?? null,
      maxDurationMs: maxDurationMs ?? null,
    },
  )

export const testPortDownloadSpeed = (
  port: number,
  protocol: InboundProtocol,
  source?: string | null,
  maxBytes?: number | null,
  maxDurationMs?: number | null,
): Promise<DownloadSpeedTestResult> =>
  invokeDesktopOnly(
    'test_port_download_speed',
    () => t('errors.chainEgressDesktopOnly'),
    {
      port,
      protocol,
      source: source ?? null,
      maxBytes: maxBytes ?? null,
      maxDurationMs: maxDurationMs ?? null,
    },
  )

export const cancelDownloadSpeedTest = (): Promise<void> =>
  invokeOrValue('cancel_download_speed_test', undefined)

export const queryNodeEgressInfo = (
  nodeName: string,
  profileId?: string | null,
  timeoutMs?: number | null,
): Promise<DirectEgressInfo> =>
  invokeOrMock('query_node_egress_info', (m) => m.queryNodeEgressInfo(), {
    nodeName,
    profileId: profileId ?? null,
    timeoutMs: timeoutMs ?? null,
  })

export const retryNodeIpQualitySource = (
  nodeName: string,
  source: 'cleanip' | 'ippure',
  existingReport: NodeIpQualityReport,
  profileId?: string | null,
  timeoutMs?: number | null,
): Promise<NodeIpQualityReport> =>
  invokeOrValue('retry_node_ip_quality_source', existingReport, {
    nodeName,
    profileId: profileId ?? null,
    source,
    existingReport,
    timeoutMs: timeoutMs ?? null,
  })

export const queryNodeIpQuality = (
  nodeName: string,
  profileId?: string | null,
  timeoutMs?: number | null,
): Promise<NodeIpQualityReport> =>
  invokeOrMock('query_node_ip_quality', (m) => m.queryNodeIpQuality(), {
    nodeName,
    profileId: profileId ?? null,
    timeoutMs: timeoutMs ?? null,
  })

export const queryNodeMediaUnlock = (
  nodeName: string,
  profileId?: string | null,
  timeoutMs?: number | null,
): Promise<NodeMediaUnlockReport> =>
  invokeOrMock('query_node_media_unlock', (m) => m.queryNodeMediaUnlock(), {
    nodeName,
    profileId: profileId ?? null,
    timeoutMs: timeoutMs ?? null,
  })

/**
 * Test a saved residential exit through a real chain:
 * selected upstream node -> authenticated residential exit -> target.
 * The backend reads the stored credentials by exit id, so unsaved edits can
 * never be tested. Browser preview has no kernel, so it must fail explicitly
 * instead of returning a fabricated result.
 */
export const testResidentialProxy = (
  residentialProxyId: string,
  profileId: string,
  nodeName: string,
): Promise<ResidentialProxyTestResult> =>
  invokeDesktopOnly(
    'test_residential_proxy',
    () => t('residentialI18n.test.desktopRequired'),
    { residentialProxyId, profileId, nodeName },
  )

export const testChainNodeExit = (
  exitProfileId: string,
  exitNodeName: string,
  upstreamProfileId: string,
  upstreamNodeName: string,
): Promise<ResidentialProxyTestResult> =>
  invokeDesktopOnly(
    'test_chain_node_exit',
    () => t('residentialI18n.test.desktopRequired'),
    { exitProfileId, exitNodeName, upstreamProfileId, upstreamNodeName },
  )

export const testPortMappingDelay = (
  id: string,
  testUrl?: string,
  timeoutMs?: number,
): Promise<number> =>
  invokeOrMock('test_port_mapping_delay', (m) => m.simulateLatency(), {
    id,
    testUrl: testUrl || null,
    timeoutMs: timeoutMs || null,
  })

export const testAllPortMappingsDelay = (
  testUrl?: string,
  timeoutMs?: number,
  concurrency?: number,
): Promise<NodeLatencyResult[]> =>
  invokeOrMock(
    'test_all_port_mappings_delay',
    (m) => m.testAllPortMappingsDelay(),
    {
      testUrl: testUrl || null,
      timeoutMs: timeoutMs || null,
      concurrency: concurrency || null,
    },
  )

let fallbackStatusRequest: Promise<PortFallbackStatus[]> | null = null

export async function getPortFallbackStatuses(): Promise<PortFallbackStatus[]> {
  if (!isTauriEnvironment()) {
    return []
  }
  if (!fallbackStatusRequest) {
    fallbackStatusRequest = invoke<PortFallbackStatus[]>(
      'get_port_fallback_statuses',
    ).finally(() => {
      fallbackStatusRequest = null
    })
  }
  return fallbackStatusRequest
}

// ----------------------------------------------------------------------------
// Profile & Subscription Management API
// ----------------------------------------------------------------------------

export const getProfiles = (): Promise<ProfileItem[]> =>
  invokeOrMock('get_profiles', (m) => m.getProfiles())

export const addRemoteProfile = (
  name: string,
  url: string,
  intervalMins: number,
  userAgent?: string | null,
): Promise<ProfileItem> =>
  invokeOrMock(
    'add_remote_profile',
    (m) => m.addRemoteProfile(name, url, intervalMins, userAgent),
    { name, url, intervalMins, userAgent: userAgent?.trim() || null },
  )

export const addLocalProfile = (
  name: string,
  filePath: string,
): Promise<ProfileItem> =>
  invokeOrMock('add_local_profile', (m) => m.addLocalProfile(name, filePath), {
    name,
    filePath,
  })

export const updateProfile = (id: string): Promise<ProfileItem> =>
  invokeOrMock('update_profile', (m) => m.updateProfile(id), { id })

export const editProfile = (
  id: string,
  name: string,
  url: string | undefined,
  intervalMins: number,
  userAgent?: string | null,
): Promise<ProfileItem> =>
  invokeOrMock(
    'edit_profile',
    (m) => m.editProfile(id, name, url, intervalMins, userAgent),
    {
      id,
      name,
      url: url || null,
      intervalMins,
      userAgent: userAgent?.trim() || null,
    },
  )

export const setProfileEnabled = (
  id: string,
  enabled: boolean,
): Promise<ProfileItem> =>
  invokeOrMock('set_profile_enabled', (m) => m.setProfileEnabled(id, enabled), {
    id,
    enabled,
  })

export const deleteProfile = (id: string): Promise<void> =>
  invokeOrValue('delete_profile', undefined, { id })

export const getProfileNodes = (profileId: string): Promise<ProxyNode[]> =>
  invokeOrMock('get_profile_nodes', (m) => m.getProfileNodes(profileId), {
    profileId,
  })

export const openAppDataDir = (): Promise<void> =>
  invokeOrValue('open_app_data_dir', undefined)

export const openFileInFolder = (filePath: string): Promise<void> =>
  invokeOrValue('open_file_in_folder', undefined, { filePath })

export const getAppDir = (): Promise<string> =>
  invokeOrValue(
    'get_app_dir',
    'D:\\Users\\sheepyu\\AppData\\Local\\com.mihomo.multi',
  )

export const getAllNodes = (): Promise<ProxyNode[]> =>
  invokeOrMock('get_all_nodes', (m) => m.getAllNodes())

export const testNodeDelay = (
  nodeName: string,
  testUrl?: string,
  timeoutMs?: number,
  skipCache?: boolean,
): Promise<number> =>
  invokeOrMock('test_node_delay', (m) => m.simulateLatency(), {
    nodeName,
    testUrl: testUrl || null,
    timeoutMs: timeoutMs || null,
    skipCache: skipCache ?? false,
  })

export const testNodesDelayBatch = (
  nodeNames: string[],
  testUrl?: string,
  timeoutMs?: number,
  concurrency?: number,
): Promise<NodeLatencyResult[]> =>
  invokeOrMock(
    'test_nodes_delay_batch',
    (m) => m.testNodesDelayBatch(nodeNames),
    {
      nodeNames,
      testUrl: testUrl || null,
      timeoutMs: timeoutMs || null,
      concurrency: concurrency || null,
    },
  )

export const cancelLatencyProbe = (): Promise<void> =>
  invokeOrValue('cancel_latency_probe', undefined)

export const getLatencyCache = (): Promise<Record<string, number | null>> =>
  invokeOrValue('get_latency_cache', {})

export const clearLatencyCache = (): Promise<void> =>
  invokeOrValue('clear_latency_cache', undefined)

// ----------------------------------------------------------------------------
// Drift Guard, Updates & System Integration API
// ----------------------------------------------------------------------------

export const getDriftReports = (): Promise<PortDriftReport[]> =>
  invokeOrValue('get_drift_reports', [])

export const getAutoUpdaterStatus = (): Promise<AutoUpdaterStatus> =>
  invokeOrMock('get_auto_updater_status', (m) => m.getAutoUpdaterStatus())

export const triggerAutoUpdateCheck = (): Promise<AutoUpdateEventPayload[]> =>
  invokeOrValue('trigger_auto_update_check', [])

export const getLanIpAddresses = (): Promise<LanIpInfo[]> =>
  invokeOrMock('get_lan_ip_addresses', (m) => m.getLanIpAddresses())

export const checkKernelUpdate = (): Promise<KernelUpdateCheckResult> =>
  invokeOrMock('check_kernel_update', (m) => m.checkKernelUpdate())

export const upgradeKernel = (): Promise<KernelUpgradeResult> =>
  invokeOrMock('upgrade_kernel', (m) => m.upgradeKernel())

export const checkAppUpdate = (): Promise<AppUpdateCheckResult> =>
  invokeOrMock('check_app_update', (m) => m.checkAppUpdate())

export const installAppUpdate = (
  downloadUrl: string,
  fileName: string,
  packageType: string,
): Promise<AppUpdateInstallResult> =>
  invokeOrMock('install_app_update', (m) => m.installAppUpdate(packageType), {
    downloadUrl,
    fileName,
    packageType,
  })

export const setSystemProxy = (
  enabled: boolean,
  port?: number | null,
): Promise<SystemProxyStatus> =>
  invokeOrMock('set_system_proxy', (m) => m.setSystemProxy(enabled, port), {
    enabled,
    port: port ?? null,
  })

export const getSystemProxyStatus = (): Promise<SystemProxyStatus> =>
  invokeOrMock('get_system_proxy_status', (m) => m.getSystemProxyStatus())

export const setEnvProxy = (
  enabled: boolean,
  port?: number | null,
): Promise<EnvProxyStatus> =>
  invokeOrMock('set_env_proxy', (m) => m.setEnvProxy(enabled, port), {
    enabled,
    port: port ?? null,
  })

export const getEnvProxyStatus = (): Promise<EnvProxyStatus> =>
  invokeOrMock('get_env_proxy_status', (m) => m.getEnvProxyStatus())

export const setTun = (
  enabled: boolean,
  port?: number | null,
): Promise<TunStatus> =>
  invokeOrMock('set_tun', (m) => m.setTun(enabled, port), {
    enabled,
    port: port ?? null,
  })

export const getTunStatus = (): Promise<TunStatus> =>
  invokeOrMock('get_tun_status', (m) => m.getTunStatus())

export const restartAsAdmin = (): Promise<void> =>
  invokeOrValue('restart_as_admin', undefined)

export const getDefaultBypassList = (): Promise<string[]> =>
  invokeOrMock('get_default_bypass_list', (m) => m.getDefaultBypassList())

export const getUwpLoopbackStatus = (): Promise<UwpLoopbackStats> =>
  invokeOrMock('get_uwp_loopback_status', (m) => m.getUwpLoopbackStatus())

export const refreshUwpLoopbackStatus = (): Promise<UwpLoopbackStats> =>
  invokeOrMock('refresh_uwp_loopback_status', (m) =>
    m.getUwpLoopbackStatus(true),
  )

export const exemptAllUwpLoopback = (): Promise<UwpLoopbackStats> =>
  invokeOrMock('exempt_all_uwp_loopback', (m) => m.exemptAllUwpLoopback())

export const clearAllUwpLoopback = (): Promise<UwpLoopbackStats> =>
  invokeOrMock('clear_all_uwp_loopback', (m) => m.clearAllUwpLoopback())

export const getUwpAppList = (): Promise<UwpAppInfo[]> =>
  invokeOrMock('get_uwp_app_list', (m) => m.getUwpAppList())

export const resetWindowSize = (): Promise<void> =>
  invokeOrValue('reset_window_size', undefined)

export const exitApp = (): Promise<void> => invokeOrValue('exit_app', undefined)

export const hideWindow = (): Promise<void> =>
  invokeOrValue('hide_window', undefined)

export const showWindow = (): Promise<void> =>
  invokeOrValue('show_window', undefined)

export const appReady = (): Promise<void> =>
  invokeOrValue('app_ready', undefined)

/**
 * Pushes the effective application locale to the native backend so tray menu labels,
 * tooltip text and tray error dialogs follow the UI language. The backend keeps the
 * locale while lightweight mode has destroyed the webview.
 */
let localeSyncQueue: Promise<void> = Promise.resolve()

export function setUiLocale(locale: 'zh-CN' | 'en-US'): Promise<void> {
  if (!isTauriEnvironment()) return Promise.resolve()
  const request = localeSyncQueue
    .catch(() => {})
    .then(() => invoke<void>('set_ui_locale', { locale }))
  localeSyncQueue = request
  return request
}

export const getRulesInfo = (): Promise<MrsRulesInfo> =>
  invokeOrMock('get_rules_info', (m) => m.getRulesInfo())

export const updateRules = (): Promise<MrsRulesInfo> =>
  invokeOrMock('update_rules', (m) => m.getRulesInfo())

export const getConnections = (): Promise<ConnectionSnapshot> =>
  invokeOrMock('get_connections', (m) => m.getConnections())

export const getSniffedAccessLogs = (
  sinceEpochMs: number,
): Promise<SniffedAccessLogEntry[]> =>
  invokeOrValue('get_sniffed_access_logs', [], { sinceEpochMs })

export const closeConnection = (id: string): Promise<void> =>
  invokeOrValue('close_connection', undefined, { id })

export const closeAllConnections = (): Promise<void> =>
  invokeOrValue('close_all_connections', undefined)

export const getPortProcessHistory = (
  port: number,
): Promise<PortProcessUsageItem[]> =>
  invokeOrValue('get_port_process_history', [], { port })

export const clearPortProcessHistory = (port: number): Promise<void> =>
  invokeOrValue('clear_port_process_history', undefined, { port })

export async function openSnifferWebview(
  url: string,
  proxyPort?: number | null,
): Promise<number> {
  if (!isTauriEnvironment()) {
    if (typeof window !== 'undefined') {
      window.open(url, '_blank', 'noopener,noreferrer')
    }
    return proxyPort ?? 7890
  }
  return invoke<number>('open_sniffer_webview', {
    url,
    proxyPort: proxyPort ?? null,
  })
}

export const closeSnifferWebview = (): Promise<void> =>
  invokeOrValue('close_sniffer_webview', undefined)

export async function openConfigFilePicker(): Promise<string | null> {
  if (!isTauriEnvironment()) {
    return 'D:\\MockPath\\clash_config.yaml'
  }
  const selected = await openDialog({
    multiple: false,
    directory: false,
    filters: [
      {
        name: t('filePicker.clashYaml'),
        extensions: ['yaml', 'yml'],
      },
      {
        name: t('filePicker.allFiles'),
        extensions: ['*'],
      },
    ],
  })
  return typeof selected === 'string' ? selected : null
}

export const DEFAULT_AVAILABILITY_WEIGHTS: AvailabilityWeights = {
  timeoutCount: 20,
  timeoutDuration: 15,
  connectionErrors: 20,
  avgSpeed: 15,
  maxSpeed: 10,
  minSpeed: 5,
  latencyQuality: 15,
}

export const getNodeAnalyticsDashboard = (
  windowHours: number,
): Promise<NodeAnalyticsDashboard> =>
  invokeOrMock(
    'get_node_analytics_dashboard',
    (m) =>
      m.getNodeAnalyticsDashboard(windowHours, DEFAULT_AVAILABILITY_WEIGHTS),
    { windowHours },
  )

export const getNodeAnalyticsWeights = (): Promise<AvailabilityWeights> =>
  invokeOrValue('get_node_analytics_weights', {
    ...DEFAULT_AVAILABILITY_WEIGHTS,
  })

export const setNodeAnalyticsWeights = (
  weights: AvailabilityWeights,
): Promise<AvailabilityWeights> =>
  invokeOrValue('set_node_analytics_weights', weights, { weights })

export const clearNodeAnalytics = (): Promise<void> =>
  invokeOrValue('clear_node_analytics', undefined)

export const getSystemNetworkStatus = (): Promise<SystemNetworkStatus> =>
  invokeOrMock('get_system_network_status', (m) => m.getSystemNetworkStatus())

export const checkSystemNetworkStatus = (): Promise<SystemNetworkStatus> =>
  invokeOrMock('check_system_network_status', (m) => m.getSystemNetworkStatus())

export async function onSystemNetworkChanged(
  handler: (status: SystemNetworkStatus) => void,
): Promise<UnlistenFn> {
  if (!isTauriEnvironment()) {
    return () => {}
  }
  return listen<SystemNetworkStatus>('system-network-changed', (event) => {
    handler(event.payload)
  })
}

export const getCliStatus = (): Promise<CliStatus> =>
  invokeOrMock('get_cli_status', (m) => m.getCliStatus())

export const setCliAlias = (alias: string): Promise<CliStatus> =>
  invokeDesktopOnly(
    'set_cli_alias',
    'CLI alias configuration requires Tauri desktop runtime',
    { alias },
  )

export const installCli = (): Promise<CliStatus> =>
  invokeDesktopOnly(
    'install_cli',
    'CLI registration requires Tauri desktop runtime',
  )

export const uninstallCli = (): Promise<CliStatus> =>
  invokeDesktopOnly(
    'uninstall_cli',
    'CLI uninstallation requires Tauri desktop runtime',
  )

export const installCliShellIntegration = (): Promise<CliStatus> =>
  invokeDesktopOnly(
    'install_cli_shell_integration',
    'Shell integration requires Tauri desktop runtime',
  )

export const openCliDir = (): Promise<void> =>
  invokeOrValue('open_cli_dir', undefined)
