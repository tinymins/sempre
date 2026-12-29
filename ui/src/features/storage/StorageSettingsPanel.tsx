import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import {
  Descriptions,
  InputNumber,
  Select,
  Switch,
  useToast,
} from '@acme/components'
import { HardDrive, RefreshCw, Save } from 'lucide-react'
import { Button, Card, ConfirmDialog, Field, Input, Spinner } from '../../components/ui'
import { api } from '../../lib/api'
import { formatBytes } from '../../lib/format'
import { useI18n } from '../../lib/i18n'
import { useSession } from '../../lib/session'
import { StorageAlerts, StorageStrategyTable, mediaTag } from './StoragePolicySection'
import type { StorageApiResponse, StorageConfig } from './types'

const PRESET_INTERVALS = [0, 60, 3600, 10800, 21600, 43200, 86400] as const
const CUSTOM_INTERVAL = 'custom'
const UNLIMITED_DISK = 'unlimited'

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
    (draft.stats_save_interval_seconds > 0 ? Math.max(1, Math.round(draft.stats_save_interval_seconds / 60)) : 60)
  const health = data.inspection.health
  const intervalSelectValue = useCustomInterval ? CUSTOM_INTERVAL : draft.stats_save_interval_seconds

  const defaultInterval = data.openwrt ? 86400 : 60
  const defaultDiskMiB = data.openwrt ? 128 : 32
  const withDefault = (label: string, isDefault: boolean) =>
    isDefault ? `${label}${zh ? '（默认）' : ' (default)'}` : label

  const intervalOptions = [
    { value: 0, label: zh ? '关闭定时保存' : 'Disabled (manual / shutdown only)' },
    { value: 60, label: withDefault(zh ? '每 1 分钟' : 'Every 1 minute', defaultInterval === 60) },
    { value: 3600, label: zh ? '每 1 小时' : 'Every 1 hour' },
    { value: 10800, label: zh ? '每 3 小时' : 'Every 3 hours' },
    { value: 21600, label: zh ? '每 6 小时' : 'Every 6 hours' },
    { value: 43200, label: zh ? '每 12 小时' : 'Every 12 hours' },
    { value: 86400, label: withDefault(zh ? '每 24 小时' : 'Every 24 hours', defaultInterval === 86400) },
    { value: CUSTOM_INTERVAL, label: zh ? '自定义分钟数' : 'Custom minutes' },
  ]
  const ramLimitOptions = [2, 4, 8, 16, 32, 64].map((mib) => ({
    value: mib * 1024 * 1024,
    label: withDefault(`${mib} MiB`, mib === 4),
  }))
  const diskLimitOptions = [
    ...[16, 32, 64, 128, 256, 512, 1024].map((mib) => ({
      value: mib * 1024 * 1024,
      label: withDefault(mib === 1024 ? '1 GiB' : `${mib} MiB`, mib === defaultDiskMiB),
    })),
    { value: UNLIMITED_DISK, label: zh ? '不限' : 'Unlimited' },
  ]

  const activeCore = data.active_core ?? 'sing-box'
  const supportsCoreCacheDb = activeCore === 'sing-box'
  const cacheLocationLabel = !supportsCoreCacheDb
    ? zh
      ? `当前核心 (${activeCore}) 不使用 sing-box cache.db`
      : `Not used by active core (${activeCore})`
    : data.core_cache_enabled === false
      ? zh
        ? '当前配置未启用 (cache_file.enabled = false)'
        : 'Disabled in active config (cache_file.enabled = false)'
      : data.effective_core_cache_path ?? `${data.effective_core_workdir}/cache.db`
  const cacheStatusLabel = !supportsCoreCacheDb
    ? zh
      ? '当前核心不适用'
      : 'N/A for active core'
    : data.core_cache_enabled === false
      ? zh
        ? '未启用'
        : 'Disabled'
      : formatBytes(data.core_cache_bytes)

  return (
    <div className="space-y-5">
      <StorageAlerts data={data} zh={zh} />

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
            { label: zh ? 'cache.db 状态' : 'cache.db status', children: cacheStatusLabel },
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
                placeholder={data.openwrt ? '/tmp/sempre/data' : data.config.data_dir}
              />
              {data.openwrt ? (
                <div className="flex flex-wrap gap-2">
                  {['/tmp/sempre/data', '/mnt/sda1/sempre', '/mnt/nvme0n1p1/sempre'].map((preset) => (
                    <Button key={preset} size="small" onClick={() => updateDraft({ data_dir: preset })}>
                      {preset}
                    </Button>
                  ))}
                </div>
              ) : (
                <p className="text-xs leading-5 text-[var(--muted)]">
                  {zh
                    ? '保持默认路径时将原位沿用现有核心缓存与流量历史目录；指定新的独立子目录后统一切换并启用设备绑定校验。'
                    : 'Keeping the default path preserves existing core cache and traffic directories in place; specifying a custom subdirectory relocates both with device-binding protection.'}
                </p>
              )}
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
                  min={1}
                  max={10080}
                  value={customMinutes}
                  addonAfter={zh ? '分钟' : 'min'}
                  onChange={(val) => {
                    const mins = Math.max(1, Number(val ?? 1))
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

      <StorageStrategyTable
        data={data}
        draftDataDir={draft.data_dir}
        cacheLocationLabel={cacheLocationLabel}
        zh={zh}
      />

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
