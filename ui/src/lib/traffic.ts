export type TrafficDimension = 'device' | 'user' | 'host' | 'outbound' | 'process'

export type StorageMediaKind =
  | 'tmpfs'
  | 'system_overlay'
  | 'local_disk'
  | 'external_disk'
  | 'unknown'

export interface TrafficMissingRange {
  from: number
  until: number
  reason: string
}

export interface TrafficPersistenceView {
  media_kind: StorageMediaKind
  data_dir: string
  ram_bytes: number
  ram_max_bytes: number
  disk_bytes: number
  disk_max_bytes: number | null
  unsynced_bytes: number
  save_interval_seconds: number
  save_on_shutdown: boolean
  last_saved_at: number | null
  storage_error: string | null
  disk_busy_partial?: boolean
  missing_ranges: TrafficMissingRange[]
}

export interface TrafficSettings {
  window_hours: number
  retention_hours: number | null
  reset_day: number | null
  retention_months: number | null
  max_bytes: number | null
}

export interface TrafficHistory {
  settings: TrafficSettings
  storage_bytes: number
  totals: Array<{ label: string; download: number; upload: number }>
  persistence?: TrafficPersistenceView
}
