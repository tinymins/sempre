export type TopologyScenario =
  | 'all'
  | 'cn'
  | 'foreign'
  | 'adblock'
  | 'lan'
  | 'rewrite'
  | 'fallback'

export type TopologyViewMode = 'simple' | 'detailed'

export type TopologyEdgeSemantic =
  | 'primary'
  | 'domestic'
  | 'tunnel'
  | 'fakeip'
  | 'reject'
  | 'fallback'
  | 'bypass'
  | string

export interface TopologyPlatform {
  os: 'macos' | 'windows' | 'linux' | 'openwrt' | string
  arch: string
  openwrt: boolean
  network_mode: 'local' | 'gateway' | string
  ipv6_default_route: boolean
}

export interface TopologyRuntime {
  state: string
  core: string
  core_version: string
  profile_name: string
  config_revision: string
  config_source: 'runtime_config' | 'saved_config' | 'none' | string
}

export interface TopologyTakeoverHealth {
  mechanism: string
  configured: boolean
  component_ready: boolean
  verified: boolean | null
  summary: string
  detail: string
  verified_at?: string
}

export interface TopologyMetric {
  label: string
  label_en: string
  value: string
}

export interface TopologyNode {
  id: string
  tier: number
  kind: string
  title: string
  title_en: string
  subtitle: string
  status: 'healthy' | 'degraded' | 'bypassed' | 'inactive' | 'error' | string
  simple_visible: boolean
  scenarios: TopologyScenario[]
  metrics: TopologyMetric[]
  rules_summary: string[]
  config_route?: string
  debug_entry?: string
}

export interface TopologyEdge {
  id: string
  from: string
  to: string
  semantic: TopologyEdgeSemantic
  active: boolean
  simple_visible: boolean
  label: string
  label_en: string
  scenarios: TopologyScenario[]
  detail: string
}

export interface TopologyIssue {
  code: string
  severity: 'error' | 'warning' | 'info' | string
  title: string
  title_en: string
  detail: string
  node_id?: string
  fix_route?: string
}

export interface NetworkTopologyData {
  platform: TopologyPlatform
  runtime: TopologyRuntime
  takeover: TopologyTakeoverHealth
  original_system_dns: string[]
  nodes: TopologyNode[]
  edges: TopologyEdge[]
  issues: TopologyIssue[]
}

export type TopologySelection =
  | { kind: 'node'; id: string }
  | { kind: 'edge'; id: string }

export const SCENARIO_OPTIONS: Array<{
  id: TopologyScenario
  zh: string
  en: string
}> = [
  { id: 'all', zh: '全部路径', en: 'All Paths' },
  { id: 'cn', zh: '国内域名', en: 'Domestic CN' },
  { id: 'foreign', zh: '国外域名', en: 'Foreign / Proxy' },
  { id: 'adblock', zh: '广告过滤', en: 'Ad Blocking' },
  { id: 'lan', zh: '局域网 (.lan)', en: 'LAN (.lan)' },
  { id: 'rewrite', zh: 'DNS 重写', en: 'DNS Rewrite' },
  { id: 'fallback', zh: '故障降级', en: 'Watchdog Fallback' },
]

export const EDGE_SEMANTICS: Record<
  string,
  { stroke: string; dash?: string; zh: string; en: string }
> = {
  primary: { stroke: '#059669', zh: '主接管转发', en: 'Primary intercepted flow' },
  domestic: { stroke: '#0284c7', zh: '国内 / 局域网直连', en: 'Domestic / LAN direct' },
  fakeip: { stroke: '#7c3aed', zh: 'FakeIP 虚拟地址合成', en: 'FakeIP synthesis' },
  tunnel: { stroke: '#4f46e5', dash: '7 4', zh: '经代理加密上游', en: 'Encrypted via proxy' },
  fallback: { stroke: '#d97706', dash: '5 4', zh: '守护降级备选路径', en: 'Watchdog fallback' },
  reject: { stroke: '#e11d48', dash: '3 3', zh: '阻断 / 环路异常', en: 'Blocked / loop error' },
  bypass: { stroke: '#64748b', dash: '4 4', zh: '未接管 / 绕过', en: 'Bypassed / inactive' },
}
