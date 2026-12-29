import type { StorageMediaKind, TrafficPersistenceView } from '../../lib/traffic'

export interface StorageConfig {
  schema: number
  data_dir: string
  stats_save_interval_seconds: number
  save_stats_on_shutdown: boolean
  traffic_memory_max_bytes: number
  traffic_disk_max_bytes: number | null
  bound_store_id?: string | null
}

export type StorageHealth =
  | { state: 'ready' }
  | { state: 'unmounted' }
  | { state: 'directory_missing' }
  | { state: 'store_id_mismatch'; expected: string; found: string }

export interface StorageInspection {
  data_dir: string
  media_kind: StorageMediaKind
  filesystem: string | null
  mount_point: string | null
  available_bytes: number | null
  health: StorageHealth
  store_id: string | null
}

export interface StorageApiResponse {
  openwrt: boolean
  active_core?: string
  config: StorageConfig
  inspection: StorageInspection
  core_degraded: boolean
  core_degraded_reason: string | null
  effective_core_workdir: string
  core_cache_enabled?: boolean | null
  effective_core_cache_path: string | null
  core_cache_bytes: number
  remote_cache_path_override: string | null
  traffic_persistence: TrafficPersistenceView | null
  flushed?: boolean | null
}
