import { Alert, Table, Tag, type TableColumn } from '@acme/components'
import { Card } from '../../components/ui'
import type { StorageApiResponse } from './types'

interface StrategyRow {
  key: string
  category: string
  location: string
  strategy: string
}

export function mediaTag(kind: string, zh: boolean) {
  if (kind === 'tmpfs') return <Tag color="blue">{zh ? '内存 (tmpfs)' : 'RAM (tmpfs)'}</Tag>
  if (kind === 'local_disk') return <Tag color="cyan">{zh ? '本地磁盘' : 'Local disk'}</Tag>
  if (kind === 'external_disk') return <Tag color="green">{zh ? '外接存储' : 'External disk'}</Tag>
  if (kind === 'system_overlay') return <Tag color="orange">{zh ? '系统闪存 (overlay)' : 'System flash (overlay)'}</Tag>
  return <Tag>{kind}</Tag>
}

export function StorageAlerts({ data, zh }: { data: StorageApiResponse; zh: boolean }) {
  const health = data.inspection.health
  return (
    <>
      {data.inspection.media_kind === 'tmpfs' ? (
        <Alert
          type="info"
          showIcon
          message={
            zh
              ? '当前处于内存模式（/tmp tmpfs），零闪存磨损，重启后统计与 cache.db 会清空'
              : 'Running in tmpfs RAM mode: zero flash wear, cleared on reboot'
          }
          description={
            data.openwrt
              ? zh
                ? '如路由器已挂载 USB / NVMe 外接存储（如 /mnt/sda1/sempre），可在下方切换目录以跨重启保留流量统计与 sing-box cache.db。'
                : 'Point the data directory to a mounted USB/NVMe path (e.g. /mnt/sda1/sempre) to persist traffic statistics and sing-box cache.db across reboots.'
              : zh
                ? '当前存储路径位于内存文件系统，系统重启后该目录下的数据将清空。'
                : 'The selected directory resides on a RAM filesystem and will be cleared across reboots.'
          }
        />
      ) : null}

      {data.inspection.media_kind === 'system_overlay' ? (
        <Alert
          type="warning"
          showIcon
          message={
            zh
              ? '当前目录位于路由器系统闪存（overlay），长期写入会损耗板载闪存寿命'
              : 'Directory is on router system flash (overlay); frequent writes wear onboard flash'
          }
          description={
            zh
              ? '注意：sing-box 的 cache.db（含 FakeIP 映射）会在该目录下由核心直接读写，不受统计保存间隔节流。建议使用默认 /tmp/sempre/data 内存模式或外接 USB/SSD。'
              : 'Note: sing-box writes cache.db (including FakeIP) directly at its own pace, independent of the statistics save interval. Prefer /tmp/sempre/data (RAM) or external USB/SSD.'
          }
        />
      ) : null}

      {health.state === 'unmounted' ? (
        <Alert
          type="error"
          showIcon
          message={
            data.openwrt
              ? zh
                ? '目标外接存储未挂载，已阻止穿透写入根分区'
                : 'External storage is not mounted; root/overlay write-through blocked'
              : zh
                ? '目标存储卷未就绪或未挂载，已暂停向该路径写入'
                : 'Target storage volume is unavailable or unmounted; writes paused'
          }
          description={
            data.openwrt
              ? zh
                ? `路径 ${data.config.data_dir} 当前落回系统根分区，后台不会创建目录或写入任何数据。`
                : `${data.config.data_dir} currently resolves to the root filesystem; all background writes are paused.`
              : zh
                ? `路径 ${data.config.data_dir} 所在的卷当前不可访问，后台仅在内存缓冲且不会创建空挂载目录。`
                : `${data.config.data_dir} is currently inaccessible; traffic stays buffered in memory without creating directories.`
          }
        />
      ) : null}

      {health.state === 'store_id_mismatch' ? (
        <Alert
          type="error"
          showIcon
          message={
            zh
              ? '检测到外接存储设备已更换（.sempre-storage-id 不匹配），已暂停写入'
              : 'Storage device changed (.sempre-storage-id mismatch); writes paused'
          }
          description={
            zh
              ? `期望绑定标识 ${health.expected}，当前读取到 ${health.found}。如确认使用新磁盘，请点击下方“重新绑定当前磁盘”。`
              : `Expected ${health.expected}, found ${health.found}. Click "Rebind current disk" below if this drive swap was intentional.`
          }
        />
      ) : null}

      {data.core_degraded ? (
        <Alert
          type="warning"
          showIcon
          message={
            data.openwrt
              ? zh
                ? 'sing-box 当前运行在内存隔离降级目录，不会覆盖外接盘原有 cache.db'
                : 'sing-box is isolated in degraded tmpfs directory and will not overwrite external cache.db'
              : zh
                ? '核心当前运行在临时隔离降级目录，不会覆盖自定义存储原有缓存'
                : 'Core is isolated in a temporary degraded directory and will not overwrite configured storage'
          }
          description={
            zh
              ? `启动时外接盘未就绪（${data.core_degraded_reason ?? 'unmounted'}），核心工作目录已锁定在 ${data.effective_core_workdir}，待确认保存或重启后恢复。`
              : `Configured storage was unavailable at boot (${data.core_degraded_reason ?? 'unmounted'}). Core workdir is locked at ${data.effective_core_workdir} until saved or restarted.`
          }
        />
      ) : null}

      {data.remote_cache_path_override ? (
        <Alert
          type="warning"
          showIcon
          message={
            zh
              ? '当前远端订阅显式指定了绝对路径 cache_file.path'
              : 'Active remote profile specifies an explicit absolute cache_file.path'
          }
          description={
            zh
              ? `按远端订阅原样部署规范，未改写远端配置，实际 cache.db 路径为：${data.remote_cache_path_override}`
              : `Remote configuration is deployed unmodified; effective cache.db path is ${data.remote_cache_path_override}.`
          }
        />
      ) : null}
    </>
  )
}

export function StorageStrategyTable({
  data,
  draftDataDir,
  cacheLocationLabel,
  zh,
}: {
  data: StorageApiResponse
  draftDataDir: string
  cacheLocationLabel: string
  zh: boolean
}) {
  const isTmpfsMode = data.inspection.media_kind === 'tmpfs'
  const trafficLocation = data.openwrt
    ? isTmpfsMode
      ? '/tmp/sempre/run/traffic-history'
      : `${draftDataDir}/traffic`
    : data.traffic_persistence?.data_dir ?? `${draftDataDir}/traffic`

  const strategyRows: StrategyRow[] = data.openwrt
    ? [
        {
          key: 'config',
          category: zh ? '核心与系统配置' : 'Core & system config',
          location: '/etc/sempre/*.json',
          strategy: zh
            ? '仅用户修改设置或部署切换时原子落盘，只读命令零写盘'
            : 'Atomic write on real config/deployment changes only',
        },
        {
          key: 'runtime',
          category: zh ? '核心运行态与锁' : 'Core runtime & locks',
          location: '/tmp/sempre/run/',
          strategy: zh
            ? 'PID、故障重试与锁轮询纯内存运行，零闪存写入'
            : 'PID, retry state and lock polling stay in tmpfs RAM',
        },
        {
          key: 'rules',
          category: zh ? '订阅与在线规则集缓存' : 'Subscriptions & rule-set cache',
          location: '/tmp/sempre/cache/ + /etc/sempre/subscriptions/cache/',
          strategy: zh
            ? '内存暂存校验、内容哈希未变跳过刷盘，旧快照自动回收'
            : 'Staged in RAM, zero writes when hash unchanged, automatic GC',
        },
        {
          key: 'traffic',
          category: zh ? '流量历史统计' : 'Traffic statistics',
          location: trafficLocation,
          strategy: isTmpfsMode
            ? zh
              ? '内存模式仅维护单份 RAM 分段（受流量内存缓存上限约束），不重复拷贝'
              : 'Single tmpfs RAM store bounded by RAM buffer limit; no duplicate copy'
            : zh
              ? '内存实时聚合 + 按“统计数据保存间隔”增量追加，无新增零写盘'
              : 'Aggregated in RAM + incremental append on save interval; zero idle writes',
        },
        {
          key: 'cachedb',
          category: zh ? 'sing-box cache.db（节点/FakeIP）' : 'sing-box cache.db (outbound/FakeIP)',
          location: cacheLocationLabel,
          strategy: zh
            ? '由核心工作目录 (-D) 直接维护，写入频率由 sing-box 控制，不受统计保存间隔节流'
            : 'Maintained directly via sing-box -D workdir; write rate is owned by sing-box',
        },
        {
          key: 'dashboard',
          category: zh ? '核心面板静态资源 (ui)' : 'Core dashboard assets (ui)',
          location: '/etc/sempre/core-data/sing-box/ui',
          strategy: zh
            ? '流式 ZIP 校验 + 软链接挂载至核心工作目录，仅首次或更新时写入'
            : '2-pass streaming ZIP validation + symlinked into core workdir',
        },
      ]
    : [
        {
          key: 'config',
          category: zh ? '核心与系统配置' : 'Core & system config',
          location: 'state.json / dns.json / web.json',
          strategy: zh
            ? '与运行态彻底分离，内容未变自动跳过原子写盘'
            : 'Separated from runtime state; unchanged updates skip disk writes',
        },
        {
          key: 'runtime',
          category: zh ? '核心运行态与锁' : 'Core runtime & locks',
          location: 'run/runtime.json + run/*.lock',
          strategy: zh
            ? '独立承载 PID、启停状态与故障重试计数，不污染持久配置文件'
            : 'Holds PID, process state, and retry counters without dirtying state.json',
        },
        {
          key: 'rules',
          category: zh ? '订阅与在线规则集缓存' : 'Subscriptions & rule-set cache',
          location: 'subscriptions/ + run/cache/',
          strategy: zh
            ? '内容未变仅更新运行态同步时间，规则集单份硬链存储并自动回收孤立快照'
            : 'Unchanged refreshes update runtime timestamps only; single-copy hard-linked rule sets with GC',
        },
        {
          key: 'traffic',
          category: zh ? '流量历史统计' : 'Traffic statistics',
          location: trafficLocation,
          strategy: zh
            ? '进程内存单层聚合 + 按“统计数据保存间隔”增量落盘，空闲零写盘，未自定义目录时保持原路径'
            : 'Single-tier in-memory aggregation + interval disk flush with zero idle writes',
        },
        {
          key: 'cachedb',
          category: zh ? '核心工作目录与缓存（cache.db）' : 'Core working directory & cache (cache.db)',
          location: cacheLocationLabel,
          strategy: zh
            ? '未自定义目录时沿用现有核心运行目录保留历史节点选择；自定义目录后统一切换至新路径'
            : 'Preserves existing core workdir by default; relocates under custom data_dir when configured',
        },
      ]

  const strategyColumns: Array<TableColumn<StrategyRow>> = [
    { title: zh ? '数据类型' : 'Data category', dataIndex: 'category' },
    {
      title: zh ? '存储位置' : 'Storage location',
      dataIndex: 'location',
      render: (v) => <span className="font-mono text-xs break-all">{String(v)}</span>,
    },
    { title: zh ? '写入与保护策略' : 'Write & protection policy', dataIndex: 'strategy' },
  ]

  return (
    <Card className="p-4 md:p-5 space-y-4">
      <h3 className="text-sm font-semibold">
        {zh ? '各类数据存储位置与写入策略说明' : 'Data storage locations & write policies'}
      </h3>
      <Table<StrategyRow>
        rowKey="key"
        bordered
        pagination={false}
        columns={strategyColumns}
        dataSource={strategyRows}
        scroll={{ x: 640 }}
      />
    </Card>
  )
}
