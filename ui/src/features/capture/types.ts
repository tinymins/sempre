export interface CaptureSettings {
  enabled: boolean
  front_dns_port: number | null
  intercept_all_dns: boolean
  lan_interfaces: string[]
  bypass_macs: string[]
  software_offload: boolean
  offload_wan_interfaces: string[]
  geoip_update_url: string
}

export interface CaptureStatus {
  active: boolean
  tproxy_port?: number
  dns_port?: number
  configured_dns_port?: number
  core_dns_port?: number
  intercept_all_dns?: boolean
  dns_fallback?: boolean
  dns_fallback_reason?: string
  lan_interfaces?: string[]
  cn_prefixes?: number
  cn_list_age_seconds?: number
  bypass_macs?: number
  offload?: boolean
  offload_reason?: string
  kernel_nft_active?: boolean
  kernel_rule_active?: boolean
  tproxy_available?: boolean
}

export interface CaptureLanDevice {
  mac: string
  ip: string
  hostname: string
}

export interface CaptureDnsTopologyIssue {
  code:
    | 'dnsmasq_loop'
    | 'adguard_port_53_conflict'
    | 'front_dns_not_listening'
    | 'front_dns_loopback_only'
    | 'adguard_loopback_only'
    | 'adguard_upstream_file_missing'
    | 'adguard_missing_core_upstream'
    | 'adguard_cache_optimistic'
    | 'adguard_foreign_upstream'
    | string
  severity: 'error' | 'warning' | string
}

export interface CaptureDnsTopology {
  core_dns_port: number
  dnsmasq: {
    port: number
    listening: boolean
    servers: string[]
    loop_detected: boolean
  }
  adguard: {
    detected: boolean
    config_path?: string
    port?: number
    listening: boolean
    loopback_only?: boolean
    upstream_dns_file?: string
    upstream_file_missing?: boolean
    upstreams: string[]
    points_to_core: boolean
    foreign_encrypted_upstreams: string[]
    cache_optimistic: boolean
  }
  issues: CaptureDnsTopologyIssue[]
}

export interface AdGuardSystemStatus {
  installed: boolean
  binary_path: string | null
  version: string | null
  init_script: boolean
  uci_enabled: boolean
  running: boolean
  initialized: boolean
  config_path: string
  web_port: number | null
  dns_port: number | null
  usernames: string[]
  web_password_protected: boolean
}

export interface CaptureSnapshot {
  openwrt: boolean
  settings: CaptureSettings
  status: CaptureStatus
  interfaces: string[]
  lan_devices: CaptureLanDevice[]
  dns_topology: CaptureDnsTopology
  adguard_system?: AdGuardSystemStatus
}
