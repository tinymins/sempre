export type DnsProvenance = 'measured' | 'log_correlated' | 'rule_inferred' | 'unobserved'

export type DnsComponentKind =
  | 'client'
  | 'openwrt_capture'
  | 'adguard'
  | 'sempre_frontend'
  | 'sing_box'
  | 'mihomo'
  | 'dnsmasq'
  | 'upstream'
  | 'system_resolver'
  | string

export interface DnsRuleHit {
  source: string
  expression: string
  matched?: boolean
  action: string
}

export interface DnsTransportInfo {
  server: string
  protocol: string
  outbound_tag?: string
  proxy_chain?: string[]
}

export interface DnsAnswerItem {
  record_type: string
  value: string
  ttl?: number
  is_fake_ip: boolean
}

export interface DnsResponseInfo {
  rcode: string
  answers: DnsAnswerItem[]
  elapsed_ms: number
}

export interface DnsTraceNode {
  id: string
  component: DnsComponentKind
  title: string
  status: 'passed' | 'failed' | 'warning' | 'skipped' | 'info' | string
  provenance: DnsProvenance
  ambiguous?: boolean
  detail: string
  query_name?: string
  query_type?: string
  rule?: DnsRuleHit
  transport?: DnsTransportInfo
  response?: DnsResponseInfo
  evidence?: string[]
  children?: DnsTraceNode[]
}

export interface DnsQueryTrace {
  query_name: string
  query_type: string
  elapsed_ms: number
  client?: string
  observed_at?: string
  final_response?: DnsResponseInfo
  nodes: DnsTraceNode[]
}

export interface DnsEntryOption {
  id: string
  label: string
  endpoint: string
  recommended: boolean
  topology_node_id?: string
}

export interface DnsEntryComparisonRow {
  entry_id: string
  label: string
  endpoint: string
  query_type: string
  status: 'passed' | 'failed' | string
  rcode: string
  answers: DnsAnswerItem[]
  elapsed_ms: number
  error?: string
}

export interface DnsTraceFinding {
  code: string
  severity: 'error' | 'warning' | 'info' | string
  title: string
  detail: string
  evidence?: string[]
}

export interface DnsTraceReport {
  mode: 'preview' | 'active' | string
  domain: string
  is_ip_literal: boolean
  entry: string
  query_types: string[]
  queries: DnsQueryTrace[]
  comparisons?: DnsEntryComparisonRow[]
  findings?: DnsTraceFinding[]
}

export type DiagnosticsTabMode = 'full' | 'dns' | 'proxy' | 'live'
