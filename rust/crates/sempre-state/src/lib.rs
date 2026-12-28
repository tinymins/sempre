mod atomic;
mod json_shape;
mod layout;
mod migrations;
mod model;
mod mount_guard;
mod mountinfo;
mod pending;
mod rollback;
mod runtime_store;
mod schema_migration;
mod storage_config;
mod store;

pub use atomic::{
    AtomicWriteError, sync_directory, write_atomic, write_atomic_tracked, write_atomic_volatile,
};
pub use json_shape::{JsonShapeError, validate_json_shape};
pub use layout::{
    Layout, LayoutError, Mode, PORTABLE_MARKER, openwrt_host, portable_marker_enabled,
    portable_marker_path, set_portable_marker,
};
pub use model::{
    ConfigBuild, CoreState, Deployment, DesiredState, Document, Installation, Runtime,
    RuntimeFailure, RuntimeState, Selection, SourceState, StateValidationError, Subscription,
};
pub use mount_guard::{
    MountGuardError, STORE_ID_FILE, StorageHealth, StorageInspection, StorageMediaKind,
    inspect_storage_target, inspect_storage_target_with_mounts, open_verified_background_handle,
    prepare_and_bind, prepare_and_bind_with_mounts, verify_ready_for_background,
    verify_ready_for_background_with_mounts,
};
pub use mountinfo::{MountEntry, parse_mountinfo, read_system_mounts};
pub use pending::PendingConfigField;
pub use runtime_store::VolatileState;
pub use schema_migration::{
    AppliedMigration, JsonMigration, MigrationError, MigrationOutcome as JsonMigrationOutcome,
    current_ledger as current_migration_ledger, migrate_json,
    validate_ledger as validate_migration_ledger,
};
pub use storage_config::{
    DEFAULT_DESKTOP_STATS_SAVE_INTERVAL_SECONDS, DEFAULT_DESKTOP_TRAFFIC_DISK_MAX_BYTES,
    DEFAULT_STATS_SAVE_INTERVAL_SECONDS, DEFAULT_TRAFFIC_DISK_MAX_BYTES,
    DEFAULT_TRAFFIC_MEMORY_MAX_BYTES, MAX_STATS_SAVE_INTERVAL_SECONDS, MAX_TRAFFIC_DISK_MAX_BYTES,
    MAX_TRAFFIC_MEMORY_MAX_BYTES, MIN_STATS_SAVE_INTERVAL_SECONDS, MIN_TRAFFIC_DISK_MAX_BYTES,
    MIN_TRAFFIC_MEMORY_MAX_BYTES, STORAGE_SCHEMA, StorageConfig, StorageConfigError,
    StorageConfigStore,
};
pub use store::{Lease, StateError, Store};
