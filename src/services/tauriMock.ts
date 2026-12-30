import {
  APP_VERSION,
  DEFAULT_ACRYLIC_BLUR,
  DEFAULT_ACRYLIC_OPACITY,
  DEFAULT_BACKGROUND_OPACITY,
  DEFAULT_CONTROLLER_PORT,
  DEFAULT_FALLBACK_INTERVAL,
  DEFAULT_FALLBACK_LAZY,
  DEFAULT_LOG_LEVEL,
  DEFAULT_TEST_URL,
  DEFAULT_TIMEOUT_MS,
} from '../constants'
import type {
  AppConfig,
  AppStatus,
  AppUpdateCheckResult,
  AppUpdateInstallResult,
  AutoUpdaterStatus,
  AvailabilityWeights,
  CliStatus,
  ConnectionSnapshot,
  CoreStatus,
  DirectEgressInfo,
  EnvProxyStatus,
  KernelUpdateCheckResult,
  KernelUpgradeResult,
  LanIpInfo,
  MrsRulesInfo,
  NodeAnalyticsDashboard,
  NodeIpQualityReport,
  NodeLatencyResult,
  NodeMediaUnlockReport,
  PortMapping,
  ProfileItem,
  ProxyNode,
  SystemNetworkStatus,
  SystemProxyStatus,
  TunStatus,
  UwpAppInfo,
  UwpLoopbackStats,
} from '../types'

const DEFAULT_BYPASS_DOMAINS = [
  'localhost',
  '127.*',
  '10.*',
  '192.168.*',
  '<local>',
]

const MOCK_PROFILE_NODES: Record<string, ProxyNode[]> = {
  'mock-sub-1': [
    {
      name: '🇭 香港 IPLC 01',
      type: 'Shadowsocks',
      server: '1.1.1.1',
      port: 10001,
    },
    {
      name: '🇭 香港 IPLC 02',
      type: 'Shadowsocks',
      server: '1.1.1.2',
      port: 10002,
    },
    { name: '🇭 香港 BGP 01', type: 'VMess', server: '1.1.1.3', port: 10003 },
    { name: '🇭 香港 IEPL 01', type: 'Trojan', server: '1.1.1.4', port: 10004 },
  ],
  'mock-sub-2': [
    {
      name: '🇯 日本 专线 01',
      type: 'Shadowsocks',
      server: '2.2.2.1',
      port: 20001,
    },
    { name: '🇯 日本 专线 02', type: 'Trojan', server: '2.2.2.2', port: 20002 },
    { name: '🇸 新加坡 01', type: 'VMess', server: '2.2.2.3', port: 20003 },
    {
      name: '🇸 新加坡 02',
      type: 'Shadowsocks',
      server: '2.2.2.4',
      port: 20004,
    },
  ],
  'mock-sub-3': [
    {
      name: '🇺 美国 洛杉矶 01',
      type: 'Shadowsocks',
      server: '3.3.3.1',
      port: 30001,
    },
    {
      name: '🇺 美国 圣何塞 01',
      type: 'Trojan',
      server: '3.3.3.2',
      port: 30002,
    },
    {
      name: '🇩 德国 法兰克福 01',
      type: 'VMess',
      server: '3.3.3.3',
      port: 30003,
    },
  ],
}

const nowSecs = () => Math.floor(Date.now() / 1000)

const sleep = (ms: number) =>
  new Promise<void>((resolve) => setTimeout(resolve, ms))

function isWindowsBrowser(): boolean {
  return (
    typeof navigator !== 'undefined' &&
    (/win/i.test(navigator.userAgent) ||
      /windows/i.test(navigator.platform || ''))
  )
}

function makeMockPortMapping(
  id: string,
  overrides: Partial<PortMapping> = {},
): PortMapping {
  return {
    id,
    port: 7891,
    protocol: 'mixed',
    profileId: 'mock-profile',
    nodeName: 'mock-node',
    enabled: true,
    bypassCn: true,
    ...overrides,
  }
}

function makeMockProfile(
  id: string,
  name: string,
  overrides: Partial<ProfileItem> = {},
): ProfileItem {
  return {
    id,
    name,
    type: 'remote',
    filePath: `profiles/${id}.yaml`,
    autoUpdateIntervalMins: 0,
    lastUpdatedAt: nowSecs(),
    nodeCount: 5,
    enabled: true,
    ...overrides,
  }
}

function makeMockCoreStatus(): CoreStatus {
  return {
    running: true,
    pid: 12345,
    controllerPort: DEFAULT_CONTROLLER_PORT,
    secret: 'mock-secret',
    version: 'Mihomo Meta v1.19.30 (Mock)',
    uptimeSeconds: 42,
    sidecarPath: 'mock/path/mihomo.exe',
  }
}

function makeMockRulesInfo(): MrsRulesInfo {
  return {
    all_present: true,
    missing: [],
    last_updated_at: nowSecs(),
    total_size: 576916,
  }
}

function makeMockNetworkStatus(): SystemNetworkStatus {
  return {
    online: true,
    lastCheckedMs: Date.now(),
    offlineSinceMs: null,
    consecutiveFailures: 0,
  }
}

async function simulateLatency(): Promise<number> {
  await sleep(200 + Math.random() * 300)
  return Math.floor(25 + Math.random() * 120)
}

export const mockApi = {
  getAppStatus: (): AppStatus => ({
    core: makeMockCoreStatus(),
    totalPorts: 0,
    activePorts: 0,
    totalProfiles: 0,
    totalNodes: 0,
    version: APP_VERSION,
    isInstalled: true,
  }),

  getCoreStatus: makeMockCoreStatus,

  getConfig: (): AppConfig => ({
    controllerPort: DEFAULT_CONTROLLER_PORT,
    controllerSecret: 'mock-secret',
    theme: 'system',
    logLevel: DEFAULT_LOG_LEVEL,
    allowLan: false,
    selectedLanIp: null,
    closeToTray: true,
    autoLaunch: false,
    silentStart: false,
    lightweightMode: false,
    acrylicEffect: false,
    acrylicBlur: DEFAULT_ACRYLIC_BLUR,
    acrylicOpacity: DEFAULT_ACRYLIC_OPACITY,
    backgroundImage: '',
    backgroundOpacity: DEFAULT_BACKGROUND_OPACITY,
    testUrl: DEFAULT_TEST_URL,
    timeoutMs: DEFAULT_TIMEOUT_MS,
    fallbackInterval: DEFAULT_FALLBACK_INTERVAL,
    fallbackLazy: DEFAULT_FALLBACK_LAZY,
    systemProxyEnabled: false,
    systemProxyPort: null,
    systemProxyBypassUser: [],
    systemProxySyncEnv: true,
    tunEnabled: false,
    tunPort: null,
    globalRules: [],
    checkUpdateOnStart: true,
    residentialProxies: [],
  }),

  savePortMapping: (mapping: PortMapping): PortMapping => ({
    ...mapping,
    id: mapping.id || `mock-port-${Date.now()}`,
  }),

  togglePortMapping: (id: string, enabled: boolean): PortMapping =>
    makeMockPortMapping(id, { enabled }),

  toggleManualFallback: (id: string, manualFallback: boolean): PortMapping =>
    makeMockPortMapping(id, { manualFallback }),

  togglePortAutoHeal: (id: string, autoHeal: boolean): PortMapping =>
    makeMockPortMapping(id, { autoHeal }),

  swapPortFallback: (id: string): PortMapping =>
    makeMockPortMapping(id, { manualFallback: false }),

  simulateLatency,

  testNodesDelayBatch: async (
    nodeNames: string[],
  ): Promise<NodeLatencyResult[]> => {
    await sleep(600)
    return nodeNames.map((name) => ({
      name,
      latency: Math.floor(20 + Math.random() * 200),
    }))
  },

  testAllPortMappingsDelay: async (): Promise<NodeLatencyResult[]> => {
    await sleep(600)
    return []
  },

  queryDirectEgressInfo: (): DirectEgressInfo => ({
    ip: '127.0.0.1',
    region: '本地网络 · 本机',
    countryCode: 'CN',
    isp: '局域网/本机回环',
    latencyMs: 15,
    source: 'mock',
  }),

  queryNodeEgressInfo: (): DirectEgressInfo => ({
    ip: '141.11.146.79',
    region: 'Hong Kong · Kwai Chung',
    countryCode: 'HK',
    isp: 'Mock Proxy Network',
    latencyMs: 42,
    source: 'mock',
  }),

  queryNodeIpQuality: (): NodeIpQualityReport => ({
    probedAtMs: Date.now(),
    ip: '141.11.146.79',
    ipConsistent: true,
    countryCode: 'HK',
    locationDisplay: '香港 · 葵青区',
    asn: 134972,
    asnOrg: 'IKUUU NETWORK LTD',
    timezone: 'Asia/Hong_Kong',
    purityScore: 70,
    networkCategory: 'datacenter',
    nativeStatus: 'broadcast',
    cleanip: {
      ip: '141.11.146.79',
      score: 69,
      grade: 'C',
      ipType: 'IDC',
      country: '香港',
      countryCode: 'HK',
      asn: 134972,
      asnOrg: 'IKUUU NETWORK LTD',
      networkType: 'Datacenter',
      nativeOrBroadcast: 'BROADCAST',
      rpkiStatus: 'invalid',
      typeTags: ['cloud'],
      riskLevel: 'Clean',
      riskScore: 31,
      isDatacenter: true,
      isProxy: false,
      isResidentialProxy: false,
      isVpn: false,
      isTor: false,
      isCrawler: false,
      isAbuser: false,
      isMobile: false,
      dnsblCount: 0,
      abuseReports: 0,
      latencyMs: 320,
    },
    ippure: {
      ip: '141.11.146.79',
      asn: 134972,
      asOrganization: 'IKUUU NETWORK LTD',
      country: 'Hong Kong',
      countryCode: 'HK',
      city: 'Kwai Chung',
      timezone: 'Asia/Hong_Kong',
      fraudScore: 29,
      isResidential: false,
      isBroadcast: true,
      latencyMs: 280,
    },
  }),

  queryNodeMediaUnlock: (): NodeMediaUnlockReport => ({
    probedAtMs: Date.now(),
    items: [
      {
        id: 'chatgpt',
        name: 'ChatGPT',
        category: 'ai',
        status: 'blocked',
        region: 'HK',
        latencyMs: 180,
      },
      {
        id: 'claude',
        name: 'Claude',
        category: 'ai',
        status: 'blocked',
        region: 'HK',
        latencyMs: 210,
      },
      {
        id: 'gemini',
        name: 'Gemini',
        category: 'ai',
        status: 'blocked',
        region: 'HK',
        latencyMs: 195,
      },
      {
        id: 'tiktok',
        name: 'TikTok',
        category: 'social',
        status: 'blocked',
        region: null,
        latencyMs: 240,
      },
      {
        id: 'netflix',
        name: 'Netflix',
        category: 'streaming',
        status: 'unlocked',
        region: 'HK',
        latencyMs: 310,
      },
      {
        id: 'youtube',
        name: 'YouTube',
        category: 'streaming',
        status: 'unlocked',
        region: 'HK',
        latencyMs: 260,
      },
    ],
  }),

  getProfiles: (): ProfileItem[] => [
    makeMockProfile('mock-sub-1', '香港专线订阅', {
      url: 'https://example.com/sub-hk',
      autoUpdateIntervalMins: 60,
      nodeCount: 4,
      subscriptionInfo: {
        upload: 9823718108,
        download: 37604665872,
        total: 322122547200,
        expireAt: nowSecs() + 86400 * 45,
      },
    }),
    makeMockProfile('mock-sub-2', '亚太优化订阅', {
      url: 'https://example.com/sub-asia',
      autoUpdateIntervalMins: 120,
      nodeCount: 4,
      subscriptionInfo: {
        remainingBytes: 520 * 1024 * 1024 * 1024,
        neverExpires: true,
        resetDays: 30,
      },
    }),
    makeMockProfile('mock-sub-3', '欧美跨国专线', {
      type: 'local',
      nodeCount: 3,
    }),
  ],

  addRemoteProfile: (
    name: string,
    url: string,
    intervalMins: number,
    userAgent?: string | null,
  ): ProfileItem =>
    makeMockProfile('mock-remote-1', name, {
      url,
      autoUpdateIntervalMins: intervalMins,
      userAgent: userAgent?.trim() || null,
    }),

  addLocalProfile: (name: string, filePath: string): ProfileItem =>
    makeMockProfile('mock-local-1', name, {
      type: 'local',
      filePath,
      nodeCount: 3,
    }),

  updateProfile: (id: string): ProfileItem =>
    makeMockProfile(id, 'Updated Profile'),

  editProfile: (
    id: string,
    name: string,
    url: string | undefined,
    intervalMins: number,
    userAgent?: string | null,
  ): ProfileItem =>
    makeMockProfile(id, name, {
      type: url ? 'remote' : 'local',
      url,
      autoUpdateIntervalMins: intervalMins,
      userAgent: url ? userAgent?.trim() || null : null,
    }),

  setProfileEnabled: (id: string, enabled: boolean): ProfileItem =>
    makeMockProfile(id, 'Mock Profile', { enabled }),

  getProfileNodes: (profileId: string): ProxyNode[] =>
    MOCK_PROFILE_NODES[profileId] ?? [],

  getAllNodes: (): ProxyNode[] => Object.values(MOCK_PROFILE_NODES).flat(),

  getAutoUpdaterStatus: (): AutoUpdaterStatus => ({
    running: true,
    autoUpdateEnabled: true,
    checkIntervalSecs: 60,
    lastCheckTimestamp: nowSecs(),
    totalManagedProfiles: 0,
    eligibleProfilesCount: 0,
  }),

  getLanIpAddresses: (): LanIpInfo[] => [
    { ip: '192.168.31.28', name: 'WLAN' },
    { ip: '10.254.254.254', name: 'Loopback-WSL' },
  ],

  checkKernelUpdate: (): KernelUpdateCheckResult => ({
    installMode: 'installed',
    targetPath: 'mock/binaries/mihomo.exe',
    currentVersion: 'Mihomo Meta v1.19.30',
    latestVersion: 'v1.19.30',
    hasUpdate: false,
  }),

  upgradeKernel: (): KernelUpgradeResult => ({
    previousVersion: 'Mihomo Meta v1.19.30',
    currentVersion: 'Mihomo Meta v1.19.30',
    targetPath: 'mock/binaries/mihomo.exe',
    installMode: 'installed',
  }),

  checkAppUpdate: (): AppUpdateCheckResult => {
    const installer = {
      name: 'mihomo-multi-setup-1.0.0.exe',
      downloadUrl:
        'https://github.com/ygq-future/mihomo-multi/releases/download/v1.0.0/mihomo-multi-setup-1.0.0.exe',
      size: 15728640,
      packageType: 'installer' as const,
    }
    return {
      currentVersion: APP_VERSION,
      latestVersion: APP_VERSION,
      hasUpdate: false,
      releaseName: 'Mihomo Multi v1.0.0 (Mock)',
      releaseNotes: 'Mock release notes: Initial stable release.',
      releaseUrl: 'https://github.com/ygq-future/mihomo-multi/releases',
      publishedAt: '2026-09-07T00:00:00Z',
      asset: installer,
      availableAssets: [
        installer,
        {
          name: 'mihomo-multi-portable-1.0.0.zip',
          downloadUrl:
            'https://github.com/ygq-future/mihomo-multi/releases/download/v1.0.0/mihomo-multi-portable-1.0.0.zip',
          size: 12582912,
          packageType: 'portable',
        },
      ],
      isInstalled: true,
    }
  },

  installAppUpdate: (packageType: string): AppUpdateInstallResult => ({
    packageType,
    filePath: 'mock/path/update',
    message: 'Mock: Update downloaded successfully',
  }),

  setSystemProxy: (
    enabled: boolean,
    port?: number | null,
  ): SystemProxyStatus => ({
    enabled,
    port: enabled ? (port ?? 7890) : null,
    bypassDomains: [...DEFAULT_BYPASS_DOMAINS],
  }),

  getSystemProxyStatus: (): SystemProxyStatus => ({
    enabled: false,
    port: null,
    bypassDomains: [...DEFAULT_BYPASS_DOMAINS],
  }),

  setEnvProxy: (enabled: boolean, port?: number | null): EnvProxyStatus => ({
    enabled,
    port: enabled ? (port ?? 7890) : null,
  }),

  getEnvProxyStatus: (): EnvProxyStatus => ({
    enabled: false,
    port: null,
  }),

  setTun: (enabled: boolean, port?: number | null): TunStatus => ({
    enabled,
    active: enabled,
    port: enabled ? (port ?? 7890) : null,
    elevated: true,
    pendingElevation: false,
  }),

  getTunStatus: (): TunStatus => ({
    enabled: false,
    active: false,
    port: null,
    elevated: false,
    pendingElevation: false,
  }),

  getDefaultBypassList: (): string[] => [
    'localhost',
    '127.*',
    '10.*',
    ...Array.from({ length: 16 }, (_, i) => `172.${16 + i}.*`),
    '192.168.*',
    '<local>',
  ],

  getUwpLoopbackStatus: (withCounts = false): UwpLoopbackStats => {
    const isWin = isWindowsBrowser()
    return {
      supported: isWin,
      exemptedCount: isWin ? 120 : 0,
      totalCount: isWin ? 129 : 0,
      ...(withCounts ? { cleanedCount: 0, newlyExemptedCount: 0 } : {}),
      autoExempt: false,
    }
  },

  exemptAllUwpLoopback: (): UwpLoopbackStats => ({
    supported: true,
    exemptedCount: 129,
    totalCount: 129,
    autoExempt: true,
  }),

  clearAllUwpLoopback: (): UwpLoopbackStats => ({
    supported: true,
    exemptedCount: 0,
    totalCount: 129,
    autoExempt: false,
  }),

  getUwpAppList: (): UwpAppInfo[] => {
    if (!isWindowsBrowser()) return []
    return [
      {
        name: 'Microsoft Store',
        moniker: 'microsoft.windowsstore_8wekyb3d8bbwe',
        sid: 'S-1-15-2-1609473798-1231923017-684268153-4268514328-882773646-2760585773-1760938157',
        exempted: true,
      },
      {
        name: 'Windows 终端',
        moniker: 'microsoft.windowsterminal_8wekyb3d8bbwe',
        sid: 'S-1-15-2-1254322593-4214477733-4163864258-4245696707-2071662337-195254785-237729376',
        exempted: true,
      },
      {
        name: 'Windows 相机',
        moniker: 'microsoft.windowscamera_8wekyb3d8bbwe',
        sid: 'S-1-15-2-447965956-1595884426-2614601585-2128949372-556907266-1570989533-1058743812',
        exempted: false,
      },
    ]
  },

  getRulesInfo: makeMockRulesInfo,

  getConnections: (): ConnectionSnapshot => ({
    downloadTotal: 1048576,
    uploadTotal: 524288,
    connections: [
      {
        id: 'mock-conn-1',
        metadata: {
          network: 'tcp',
          type: 'HTTP',
          sourceIP: '127.0.0.1',
          destinationIP: '104.16.132.229',
          sourcePort: '51234',
          destinationPort: '443',
          inboundPort: '7890',
          inboundName: 'mixed-7890',
          host: 'api.github.com',
          dnsMode: 'normal',
          process: 'chrome.exe',
          processPath:
            'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
        },
        upload: 1024,
        download: 40960,
        start: new Date(Date.now() - 45000).toISOString(),
        chains: ['HK-Node-01', 'DIRECT'],
        rule: 'IN-PORT,7890,HK-Node-01',
      },
    ],
  }),

  getNodeAnalyticsDashboard: (
    windowHours: number,
    weights: AvailabilityWeights,
  ): NodeAnalyticsDashboard => ({
    generatedAtMs: Date.now(),
    windowHours,
    weights: { ...weights },
    totalNodes: 0,
    frequentNodes: 0,
    infrequentNodes: 0,
    healthyNodes: 0,
    warningNodes: 0,
    criticalNodes: 0,
    avgScore: 0,
    totalTimeouts: 0,
    totalTimeoutDurationMs: 0,
    totalConnectionErrors: 0,
    totalTrafficBytes: 0,
    globalPeakSpeedBps: 0,
    globalAvgSpeedBps: 0,
    nodes: [],
    timeline: [],
  }),

  getSystemNetworkStatus: makeMockNetworkStatus,

  getCliStatus: (): CliStatus => ({
    alias: 'mm',
    installed: false,
    inPath: false,
    cliDir: '',
    sourceBinary: null,
    sourceExists: false,
    shellProfileInstalled: false,
    shellProfilePath: null,
  }),
}
