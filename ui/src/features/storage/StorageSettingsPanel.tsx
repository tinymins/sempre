import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import {
  Alert,
  Descriptions,
  InputNumber,
  Select,
  Switch,
  Table,
  Tag,
  useToast,
  type TableColumn,
} from '@acme/components'
import { HardDrive, RefreshCw, Save } from 'lucide-react'
import { Button, Card, ConfirmDialog, Field, Input, Spinner } from '../../components/ui'
import { api } from '../../lib/api'
import { formatBytes } from '../../lib/format'
import { useI18n } from '../../lib/i18n'
import { useSession } from '../../lib/session'
import type { StorageApiResponse, StorageConfig } from './types'

const PRESET_INTERVALS = [0, 3600, 10800, 21600, 43200, 86400] as const
const CUSTOM_INTERVAL = 'custom'
const UNLIMITED_DISK = 'unlimited'

interface StrategyRow {
  key: string
  category: string
  location: string
  strategy: string
}

function mediaTag(kind: string, zh: boolean) {
  if (kind === 'tmpfs') return <Tag color="blue">{zh ? '内存 (tmpfs)' : 'RAM (tmpfs)'}</Tag>
  if (kind === 'external_disk') return <Tag color="green">{zh ? '外接存储' : 'External disk'}</Tag>
  if (kind === 'system_overlay') return <Tag color="orange">{zh ? '系统闪存 (overlay)' : 'System flash (overlay)'}</Tag>
  return <Tag>{kind}</Tag>
}

export function StorageSettingsPanel() {
  const { locale } = useI18n()
  const zh = locale === 'zh-CN'
  const toast = useToast()
  const { session } = useSession()
  const queryClient = useQueryClient()
  const [edits, setEdits] = useState<Partial<StorageConfig> | null>(null)
  const [customModeOverride, setCustomModeOverride] = useState<boolean | null>(null)
  const [customMinutesEdit, setCustomMinutesEdit] = useState<number | null>(null)
  const [confirmRebind, setConfirmRebind] = useState(false)

  const storage = useQuery({
    queryKey: ['storage'],
    queryFn: () => api<StorageApiResponse>(session!, '/storage'),
    enabled: Boolean(session),
  })

  const saveMutation = useMutation({
    mutationFn: ({ config, rebind }: { config: StorageConfig; rebind: boolean }) =>
      api<StorageApiResponse>(session!, '/storage', {
        method: 'PUT',
        body: JSON.stringify({ ...config, rebind }),
      }),
    onSuccess: (result) => {
      setConfirmRebind(false)
      setEdits(null)
      setCustomModeOverride(null)
      setCustomMinutesEdit(null)
      queryClient.setQueryData(['storage'], result)
      queryClient.invalidateQueries({ queryKey: ['runtime', 'traffic-history'] })
      toast.success(zh ? '数据存储配置已保存' : 'Data storage settings saved')
    },
    onError: (error) => toast.error(error.message),
  })

  const flushMutation = useMutation({
    mutationFn: () => api<StorageApiResponse>(session!, '/storage/flush', { method: 'POST' }),
    onSuccess: (result) => {
      queryClient.setQueryData(['storage'], result)
      queryClient.invalidateQueries({ queryKey: ['runtime', 'traffic-history'] })
      toast.success(
        result.flushed
          ? zh ? '已将最新统计增量落盘' : 'Incremental traffic statistics saved to disk'
          : data.inspection.media_kind === 'tmpfs'
            ? zh ? '当前为内存模式，仅维护单份内存统计无需落盘' : 'Running in tmpfs RAM mode; single RAM store requires no disk flush'
            : zh ? '无新增统计数据，已跳过写盘' : 'No new statistics; skipped disk write',
      )
    },
    onError: (error) => toast.error(error.message),
  })

  if (storage.isLoading || !storage.data) {
    return <div className="grid min-h-56 place-items-center"><Spinner /></div>
  }

  const data = storage.data
  const draft: StorageConfig = edits ? { ...data.config, ...edits } : data.config
  const updateDraft = (patch: Partial<StorageConfig>) => setEdits((prev) => ({ ...(prev ?? {}), ...patch }))
  const isPresetInterval = (PRESET_INTERVALS as readonly number[]).includes(draft.stats_save_interval_seconds)
  const useCustomInterval = customModeOverride ?? !isPresetInterval
  const customMinutes =
    customMinutesEdit ??
    (draft.stats_save_interval_seconds > 0 ? Math.max(5, Math.round(draft.stats_save_interval_seconds / 60)) : 60)
  const health = data.inspection.health
  const intervalSelectValue = useCustomInterval ? CUSTOM_INTERVAL : draft.stats_save_interval_seconds

  const intervalOptions = [
    { value: 0, label: zh ? '关闭定时保存' : 'Disabled (manual / shutdown only)' },
    { value: 3600, label: zh ? '每 1 小时' : 'Every 1 hour' },
    { value: 10800, label: zh ? '每 3 小时' : 'Every 3 hours' },
    { value: 21600, label: zh ? '每 6 小时' : 'Every 6 hours' },
    { value: 43200, label: zh ? '每 12 小时' : 'Every 12 hours' },
    { value: 86400, label: zh ? '每 24 小时（默认）' : 'Every 24 hours (default)' },
    { value: CUSTOM_INTERVAL, label: zh ? '自定义分钟数' : 'Custom minutes' },
  ]
  const ramLimitOptions = [2, 4, 8, 16, 32, 64].map((mib) => ({
    value: mib * 1024 * 1024,
    label: mib === 4 ? (zh ? '4 MiB（默认）' : '4 MiB (default)') : `${mib} MiB`,
  }))
  const diskLimitOptions = [
    ...[16, 32, 64, 128, 256, 512, 1024].map((mib) => ({
      value: mib * 1024 * 1024,
      label: mib === 128 ? (zh ? '128 MiB（默认）' : '128 MiB (default)') : mib === 1024 ? '1 GiB' : `${mib} MiB`,
    })),
    { value: UNLIMITED_DISK, label: zh ? '不限' : 'Unlimited' },
  ]

  const cacheLocationLabel =
    data.core_cache_enabled === false
      ? zh ? '当前配置未启用 (cache_file.enabled = false)' : 'Disabled in active config (cache_file.enabled = false)'
      : data.effective_core_cache_path ?? `${draft.data_dir}/sing-box/cache.db`
  const isTmpfsMode = data.inspection.media_kind === 'tmpfs'

  const strategyRows: StrategyRow[] = [
    {
      key: 'config',
      category: zh ? '核心与系统配置' : 'Core & system config',
      location: '/etc/sempre/*.json',
      strategy: zh ? '仅用户修改设置或部署切换时原子落盘，只读命令零写盘' : 'Atomic write on real config/deployment changes only',
    },
    {
      key: 'runtime',
      category: zh ? '核心运行态与锁' : 'Core runtime & locks',
      location: '/tmp/sempre/run/',
      strategy: zh ? 'PID、故障重试与锁轮询纯内存运行，零闪存写入' : 'PID, retry state and lock polling stay in tmpfs RAM',
    },
    {
      key: 'rules',
      category: zh ? '订阅与在线规则集缓存' : 'Subscriptions & rule-set cache',
      location: '/tmp/sempre/cache/ + /etc/sempre/subscriptions/cache/',
      strategy: zh ? '内存暂存校验、内容哈希未变跳过刷盘，旧快照自动回收' : 'Staged in RAM, zero writes when hash unchanged, automatic GC',
    },
    {
      key: 'traffic',
      category: zh ? '流量历史统计' : 'Traffic statistics',
      location: isTmpfsMode ? '/tmp/sempre/run/traffic-history' : `${draft.data_dir}/traffic`,
      strategy: isTmpfsMode
        ? zh ? '内存模式仅维护单份 RAM 分段（受流量内存缓存上限约束），不重复拷贝' : 'Single tmpfs RAM store bounded by RAM buffer limit; no duplicate copy'
        : zh ? '内存实时聚合 + 按“统计数据保存间隔”增量追加，无新增零写盘' : 'Aggregated in RAM + incremental append on save interval; zero idle writes',
    },
    {
      key: 'cachedb',
      category: zh ? 'sing-box cache.db（节点/FakeIP）' : 'sing-box cache.db (outbound/FakeIP)',
      location: cacheLocationLabel,
      strategy: zh ? '由核心工作目录 (-D) 直接维护，写入频率由 sing-box 控制，不受统计保存间隔节流' : 'Maintained directly via sing-box -D workdir; write rate is owned by sing-box',
    },
    {
      key: 'dashboard',
      category: zh ? '核心面板静态资源 (ui)' : 'Core dashboard assets (ui)',
      location: '/etc/sempre/core-data/sing-box/ui',
      strategy: zh ? '流式 ZIP 校验 + 软链接挂载至核心工作目录，仅首次或更新时写入' : '2-pass streaming ZIP validation + symlinked into core workdir',
    },
  ]

  const strategyColumns: Array<TableColumn<StrategyRow>> = [
    { title: zh ? '数据类型' : 'Data category', dataIndex: 'category' },
    { title: zh ? '存储位置' : 'Storage location', dataIndex: 'location', render: (v) => <span className="font-mono text-xs break-all">{String(v)}</span> },
    { title: zh ? '写入与保护策略' : 'Write & protection policy', dataIndex: 'strategy' },
  ]

  return (
    <div className="space-y-5">
      {data.inspection.media_kind === 'tmpfs' ? (
        <Alert
          type="info"
          showIcon
          message={zh ? '当前处于内存模式（/tmp tmpfs），零闪存磨损，重启后统计与 cache.db 会清空' : 'Running in tmpfs RAM mode: zero flash wear, cleared on reboot'}
          description={zh ? '如路由器已挂载 USB / NVMe 外接存储（如 /mnt/sda1/sempre），可在下方切换目录以跨重启保留流量统计与 sing-box cache.db。' : 'Point the data directory to a mounted USB/NVMe path (e.g. /mnt/sda1/sempre) to persist traffic statistics and sing-box cache.db across reboots.'}
        />
      ) : null}

      {data.inspection.media_kind === 'system_overlay' ? (
        <Alert
          type="warning"
          showIcon
          message={zh ? '当前目录位于路由器系统闪存（overlay），长期写入会损耗板载闪存寿命' : 'Directory is on router system flash (overlay); frequent writes wear onboard flash'}
          description={zh ? '注意：sing-box 的 cache.db（含 FakeIP 映射）会在该目录下由核心直接读写，不受统计保存间隔节流。建议使用默认 /tmp/sempre/data 内存模式或外接 USB/SSD。' : 'Note: sing-box writes cache.db (including FakeIP) directly at its own pace, independent of the statistics save interval. Prefer /tmp/sempre/data (RAM) or external USB/SSD.'}
        />
      ) : null}

      {health.state === 'unmounted' ? (
        <Alert
          type="error"
          showIcon
          message={zh ? '目标外接存储未挂载，已阻止穿透写入根分区' : 'External storage is not mounted; root/overlay write-through blocked'}
          description={zh ? `路径 ${data.config.data_dir} 当前落回系统根分区，后台不会创建目录或写入任何数据。` : `${data.config.data_dir} currently resolves to the root filesystem; all background writes are paused.`}
        />
      ) : null}

      {health.state === 'store_id_mismatch' ? (
        <Alert
          type="error"
          showIcon
          message={zh ? '检测到外接存储设备已更换（.sempre-storage-id 不匹配），已暂停写入' : 'Storage device changed (.sempre-storage-id mismatch); writes paused'}
          description={zh ? `期望绑定标识 ${health.expected}，当前读取到 ${health.found}。如确认使用新磁盘，请点击下方“重新绑定当前磁盘”。` : `Expected ${health.expected}, found ${health.found}. Click "Rebind current disk" below if this drive swap was intentional.`}
        />
      ) : null}

      {data.core_degraded ? (
        <Alert
          type="warning"
          showIcon
          message={zh ? 'sing-box 当前运行在内存隔离降级目录，不会覆盖外接盘原有 cache.db' : 'sing-box is isolated in degraded tmpfs directory and will not overwrite external cache.db'}
          description={zh ? `启动时外接盘未就绪（${data.core_degraded_reason ?? 'unmounted'}），核心工作目录已锁定在 ${data.effective_core_workdir}，待确认保存或重启后恢复。` : `External storage was unavailable at boot (${data.core_degraded_reason ?? 'unmounted'}). Core workdir is locked at ${data.effective_core_workdir} until saved or restarted.`}
        />
      ) : null}

      {data.remote_cache_path_override ? (
        <Alert
          type="warning"
          showIcon
          message={zh ? '当前远端订阅显式指定了绝对路径 cache_file.path' : 'Active remote profile specifies an explicit absolute cache_file.path'}
          description={zh ? `按远端订阅原样部署规范，未改写远端配置，实际 cache.db 路径为：${data.remote_cache_path_override}` : `Remote configuration is deployed unmodified; effective cache.db path is ${data.remote_cache_path_override}.`}
        />
      ) : null}

      <Card className="p-4 md:p-5 space-y-5">
        <div className="flex items-center gap-2">
          <span className="text-emerald-600"><HardDrive size={18} /></span>
          <h2 className="text-sm font-semibold">{zh ? '全局数据存储与持久化策略' : 'Global data storage & persistence'}</h2>
        </div>

        <Descriptions
          bordered
          column={2}
          items={[
            { label: zh ? '存储介质' : 'Detected media', children: <span className="flex items-center gap-2">{mediaTag(data.inspection.media_kind, zh)}{data.inspection.filesystem ? <span className="font-mono text-xs text-[var(--muted)]">{data.inspection.filesystem}</span> : null}</span> },
            { label: zh ? '可用空间' : 'Available space', children: data.inspection.available_bytes != null ? formatBytes(data.inspection.available_bytes) : '—' },
            { label: zh ? '实际核心工作目录 (-D)' : 'Effective core workdir (-D)', children: <span className="font-mono text-xs break-all">{data.effective_core_workdir}</span> },
            { label: zh ? 'cache.db 状态' : 'cache.db status', children: data.core_cache_enabled === false ? (zh ? '未启用' : 'Disabled') : formatBytes(data.core_cache_bytes) },
            { label: zh ? '流量内存缓冲 / 待落盘' : 'Traffic RAM / unsynced', children: data.traffic_persistence ? `${formatBytes(data.traffic_persistence.ram_bytes)} / ${formatBytes(data.traffic_persistence.unsynced_bytes)}` : '—' },
            { label: zh ? '流量已落盘占用' : 'Traffic disk usage', children: data.traffic_persistence ? formatBytes(data.traffic_persistence.disk_bytes) : '—' },
          ]}
        />

        <div className="grid gap-4 md:grid-cols-2">
          <Field label={zh ? '数据存储目录' : 'Data storage directory'}>
            <div className="space-y-2">
              <Input
                value={draft.data_dir}
                onChange={(event) => updateDraft({ data_dir: event.target.value })}
                placeholder="/tmp/sempre/data"
              />
              <div className="flex flex-wrap gap-2">
                {['/tmp/sempre/data', '/mnt/sda1/sempre', '/mnt/nvme0n1p1/sempre'].map((preset) => (
                  <Button key={preset} size="small" onClick={() => updateDraft({ data_dir: preset })}>
                    {preset}
                  </Button>
                ))}
              </div>
            </div>
          </Field>

          <Field label={zh ? '统计数据保存间隔' : 'Statistics save interval'}>
            <div className="space-y-2">
              <Select
                className="w-full"
                value={intervalSelectValue}
                options={intervalOptions}
                onChange={(val) => {
                  if (val === CUSTOM_INTERVAL) {
                    setCustomModeOverride(true)
                    updateDraft({ stats_save_interval_seconds: customMinutes * 60 })
                  } else {
                    setCustomModeOverride(false)
                    updateDraft({ stats_save_interval_seconds: Number(val) })
                  }
                }}
              />
              {useCustomInterval ? (
                <InputNumber
                  className="w-full"
                  min={5}
                  max={10080}
                  value={customMinutes}
                  addonAfter={zh ? '分钟' : 'min'}
                  onChange={(val) => {
                    const mins = Math.max(5, Number(val ?? 5))
                    setCustomMinutesEdit(mins)
                    updateDraft({ stats_save_interval_seconds: mins * 60 })
                  }}
                />
              ) : null}
              <p className="text-xs leading-5 text-[var(--muted)]">
                {zh
                  ? '仅控制流量统计增量写入磁盘的周期（无新增数据零写盘）；sing-box 的 cache.db 在核心工作目录内直接维护，不依赖此周期。'
                  : 'Controls incremental traffic statistics disk flushes only (zero writes when idle); sing-box maintains cache.db directly in its working directory.'}
              </p>
            </div>
          </Field>

          <Field label={zh ? '流量内存缓存上限' : 'Traffic RAM buffer limit'}>
            <Select
              className="w-full"
              value={draft.traffic_memory_max_bytes}
              options={ramLimitOptions}
              onChange={(val) => updateDraft({ traffic_memory_max_bytes: Number(val) })}
            />
          </Field>

          <Field label={zh ? '流量磁盘存储上限' : 'Traffic disk storage limit'}>
            <Select
              className="w-full"
              value={draft.traffic_disk_max_bytes ?? UNLIMITED_DISK}
              options={diskLimitOptions}
              onChange={(val) =>
                updateDraft({
                  traffic_disk_max_bytes: val === UNLIMITED_DISK ? null : Number(val),
                })
              }
            />
          </Field>
        </div>

        <div className="flex items-center justify-between rounded-lg bg-[var(--surface-hover)] px-4 py-3">
          <div>
            <p className="text-sm font-medium">{zh ? '正常关机或服务停止时保存统计数据' : 'Save statistics on clean shutdown'}</p>
            <p className="text-xs text-[var(--muted)]">{zh ? '停止守护进程前最多等待 5 秒将未落盘的流量增量同步至存储目录' : 'Flushes unsynced RAM traffic increments (5s bounded timeout) when the daemon stops cleanly'}</p>
          </div>
          <Switch
            checked={draft.save_stats_on_shutdown}
            onChange={(checked) => updateDraft({ save_stats_on_shutdown: checked })}
          />
        </div>

        <div className="flex flex-wrap gap-3">
          <Button
            variant="primary"
            disabled={saveMutation.isPending}
            onClick={() => saveMutation.mutate({ config: draft, rebind: false })}
          >
            <Save size={15} />
            {zh ? '保存存储配置' : 'Save storage settings'}
          </Button>
          <Button
            disabled={flushMutation.isPending}
            onClick={() => flushMutation.mutate()}
          >
            <RefreshCw size={15} />
            {zh ? '立即保存统计数据' : 'Save statistics now'}
          </Button>
          {health.state === 'store_id_mismatch' ? (
            <Button variant="danger" onClick={() => setConfirmRebind(true)}>
              {zh ? '重新绑定当前磁盘' : 'Rebind current disk'}
            </Button>
          ) : null}
        </div>
      </Card>

      <Card className="p-4 md:p-5 space-y-4">
        <h3 className="text-sm font-semibold">{zh ? '各类数据存储位置与写入策略说明' : 'Data storage locations & write policies'}</h3>
        <Table<StrategyRow>
          rowKey="key"
          bordered
          pagination={false}
          columns={strategyColumns}
          dataSource={strategyRows}
          scroll={{ x: 640 }}
        />
      </Card>

      <ConfirmDialog
        open={confirmRebind}
        title={zh ? '确认绑定当前外接存储设备？' : 'Rebind to current external storage device?'}
        detail={
          zh
            ? `将在 ${draft.data_dir} 绑定新的设备标识并恢复流量落盘与核心工作目录切换。`
            : `This binds the current storage device at ${draft.data_dir} and resumes persistence.`
        }
        confirmLabel={zh ? '确认重新绑定' : 'Confirm rebind'}
        cancelLabel={zh ? '取消' : 'Cancel'}
        pending={saveMutation.isPending}
        onCancel={() => setConfirmRebind(false)}
        onConfirm={() => saveMutation.mutate({ config: draft, rebind: true })}
      />
    </div>
  )
}
