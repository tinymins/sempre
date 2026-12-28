import { Alert } from '@acme/components'
import type { TrafficPersistenceView } from '../../lib/traffic'
import { useI18n } from '../../lib/i18n'

interface TrafficCoverageBannerProps {
  persistence?: TrafficPersistenceView
  isEmptyTotals: boolean
}

function formatWindow(from: number, until: number, locale: string): string {
  const fmt = new Intl.DateTimeFormat(locale === 'zh-CN' ? 'zh-CN' : 'en-US', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  })
  return `${fmt.format(new Date(from))} – ${fmt.format(new Date(until))}`
}

export function TrafficCoverageBanner({ persistence, isEmptyTotals }: TrafficCoverageBannerProps) {
  const { locale } = useI18n()
  if (!persistence) return null
  const zh = locale === 'zh-CN'
  const missing = persistence.missing_ranges ?? []

  return (
    <div className="space-y-3">
      {persistence.storage_error ? (
        <Alert
          type="error"
          showIcon
          message={zh ? '持久化存储不可用，已暂停向目标磁盘写入' : 'Persistent storage unavailable; disk writes paused'}
          description={
            zh
              ? `当前仅从内存缓存展示最新流量，绝不穿透写入根分区或覆盖不匹配设备。原因：${persistence.storage_error}`
              : `Showing live RAM traffic only without writing into root/overlay or mismatched media. Reason: ${persistence.storage_error}`
          }
        />
      ) : null}

      {persistence.disk_busy_partial ? (
        <Alert
          type="warning"
          showIcon
          message={zh ? '存储设备正在同步或响应繁忙，本次暂时仅展示内存近期流量' : 'Storage device is busy syncing; temporarily showing recent RAM traffic only'}
          description={
            zh
              ? '历史磁盘分段将在后台同步完成后自动恢复合并展示，无需手动干预。'
              : 'Historical disk segments will automatically reappear once the current disk I/O finishes.'
          }
        />
      ) : null}

      {missing.length > 0 ? (
        <Alert
          type="warning"
          showIcon
          message={
            zh
              ? '部分历史区间因达到内存缓存上限已丢弃未落盘明细'
              : 'Some unsynced intervals were dropped after reaching the RAM buffer ceiling'
          }
          description={
            zh
              ? `为保护闪存与防止阻塞，内存满时不会提前刷盘。缺失区间：${missing.map((item) => formatWindow(item.from, item.until, locale)).join('；')}`
              : `RAM pressure never triggers early disk writes. Missing windows: ${missing.map((item) => formatWindow(item.from, item.until, locale)).join('; ')}`
          }
        />
      ) : null}

      {!persistence.storage_error && missing.length === 0 && isEmptyTotals && persistence.media_kind === 'tmpfs' ? (
        <Alert
          type="info"
          showIcon
          message={
            zh
              ? '当前所选时段无流量记录（内存模式，重启会清空）'
              : 'No traffic recorded in this window (tmpfs RAM mode, cleared on reboot)'
          }
          description={
            zh
              ? '如需跨重启长期保留流量统计与核心缓存，请前往“管理 → 数据存储”配置外接 USB/SSD 目录。'
              : 'Configure an external USB/SSD directory in Management → Data storage to retain statistics across reboots.'
          }
        />
      ) : null}
    </div>
  )
}
