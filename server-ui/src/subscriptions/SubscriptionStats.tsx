import type { ModalLifecycleProps } from '../use-modal-state'
import { Modal, Pagination, Spinner, Table, ToneBadge, Tooltip, compareDate, compareText } from '@acme/components'
import { useEffect, useState } from 'react'
import { subscriptionApi } from './api'
import type { AccessStats } from './diagnostic-types'
import type { Subscription } from './types'
import { useI18n } from '../i18n/provider'

const accessTypeTone = (type: string) =>
  type.startsWith('clash') ? 'info' : type.startsWith('sing-box') ? 'success' : 'neutral'

export function SubscriptionStats({ open, afterOpenChange, subscription, onClose }: { subscription: Subscription | null; onClose: () => void } & ModalLifecycleProps) {
  const { t, date, number } = useI18n()
  const [stats, setStats] = useState<AccessStats | null>(null)
  const [page, setPage] = useState(1)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  useEffect(() => {
    if (!subscription) return
    let active = true
    void subscriptionApi.stats(subscription.id, page).then((next) => { if (active) setStats(next) })
      .catch((reason) => { if (active) setError(reason instanceof Error ? reason.message : String(reason)) })
      .finally(() => { if (active) setLoading(false) })
    return () => { active = false }
  }, [subscription, page])

  return <Modal open={open} afterOpenChange={afterOpenChange} title={t('stats.title', { name: subscription?.remark || t('configs.unnamed') })} footer={null} onCancel={onClose} size="large">
    {loading ? <div className="grid min-h-36 place-items-center"><Spinner /></div> : null}
    {error ? <p role="alert" className="text-sm text-red-600">{error}</p> : null}
    {stats ? <div className="space-y-5">
      <div className="grid grid-cols-2 gap-3 md:grid-cols-4">
        <Metric label={t('stats.totalAccess')} value={number(stats.totalAccesses)} />
        <Metric label={t('stats.todayAccess')} value={number(stats.todayAccess)} />
        <Metric label={t('stats.cachedNodes')} value={number(stats.cachedNodeCount)} />
        <Metric label={t('stats.lastAccess')} value={stats.lastAccessAt ? date(stats.lastAccessAt) : '—'} />
      </div>
      <p className="text-xs text-[var(--muted)]">{t('stats.retentionHint')}</p>
      <section><h3 className="mb-2 text-sm font-semibold">{t('stats.byFormat')}</h3>
        <div className="flex flex-wrap gap-2">{stats.accessByType.map((item) => <ToneBadge key={item.type} tone={accessTypeTone(item.type)}>{item.type.toUpperCase()}: {number(item.count)}</ToneBadge>)}</div>
      </section>
      <section><h3 className="mb-2 text-sm font-semibold">{t('stats.recent')}</h3>
        <Table rowKey="id" dataSource={stats.recentAccesses} pagination={false} scroll={{ x: 930 }} columns={[
          { title: t('common.time'), width: 170, minWidth: 170, className: 'whitespace-nowrap tabular-nums text-[var(--muted)]', sorter: (left, right) => compareDate(left.createdAt, right.createdAt), render: (_, item) => date(item.createdAt) },
          { title: t('common.format'), width: 210, minWidth: 210, className: 'whitespace-nowrap', sorter: (left, right) => compareText(left.accessType, right.accessType), render: (_, item) => <ToneBadge tone={accessTypeTone(item.accessType)}>{item.accessType.toUpperCase()}</ToneBadge> },
          { title: t('stats.nodeCount'), width: 100, minWidth: 100, className: 'whitespace-nowrap', sorter: (left, right) => (left.nodeCount ?? -1) - (right.nodeCount ?? -1), render: (_, item) => item.nodeCount === null ? '—' : number(item.nodeCount) },
          { title: t('stats.ip'), width: 160, minWidth: 160, ellipsis: true, sorter: (left, right) => compareText(left.ip, right.ip), render: (_, item) => <Tooltip title={item.ip}><span className="block truncate">{item.ip || '—'}</span></Tooltip> },
          { title: t('common.userAgent'), width: 290, minWidth: 290, ellipsis: true, sorter: (left, right) => compareText(left.userAgent, right.userAgent), render: (_, item) => <Tooltip title={item.userAgent}><span className="block truncate">{item.userAgent || '—'}</span></Tooltip> },
        ]} locale={{ emptyText: t('common.noData') }} />
        <Pagination className="mt-3" current={page} total={stats.recentAccessTotal} pageSize={20} onChange={setPage} />
      </section>
    </div> : null}
  </Modal>
}

function Metric({ label, value }: { label: string; value: string | number }) {
  return <div className="rounded-lg border border-[var(--border)] bg-[var(--background)] p-3"><p className="text-xs text-[var(--muted)]">{label}</p><strong className="mt-1 block text-lg tabular-nums">{value}</strong></div>
}
