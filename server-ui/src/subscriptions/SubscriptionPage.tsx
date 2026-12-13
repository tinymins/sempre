import { Button, Card, EmptyState, PageTitle, Popconfirm, Table, Tooltip, compareDate, compareText, useToast } from '@acme/components'
import { BarChart3, Edit3, Eye, Link2, Plus, Trash2 } from 'lucide-react'
import { useCallback, useEffect, useState } from 'react'
import { useLocation, useNavigate } from 'react-router-dom'
import { useI18n } from '../i18n/provider'
import { useModalState } from '../use-modal-state'
import { subscriptionApi } from './api'
import type { Target } from './diagnostic-types'
import { SubscriptionEditor } from './SubscriptionEditor'
import { SubscriptionLinks } from './SubscriptionLinks'
import { SubscriptionPreview } from './SubscriptionPreview'
import { SubscriptionStats } from './SubscriptionStats'
import type { Subscription } from './types'

export function SubscriptionWorkspacePage({ id }: { id: string | null }) {
  const { t } = useI18n()
  const toast = useToast()
  const navigate = useNavigate()
  const location = useLocation()
  const [targets, setTargets] = useState<Target[]>([])

  useEffect(() => {
    let active = true
    void subscriptionApi
      .targets()
      .then((next) => { if (active) setTargets(next) })
      .catch(() => undefined)
    return () => { active = false }
  }, [])

  return (
    <SubscriptionEditor
      key={id ?? 'new'}
      id={id}
      targets={targets}
      onClose={() => navigate({ pathname: '/subscriptions', search: location.search })}
      onSaved={(saved) => {
        toast.success(id ? t('common.saved') : t('common.created'))
        if (!id) {
          navigate({ pathname: `/subscriptions/${saved.id}`, search: location.search }, { replace: true })
        }
      }}
    />
  )
}

export function SubscriptionPage() {
  const { t, date, number } = useI18n()
  const toast = useToast()
  const location = useLocation()
  const navigate = useNavigate()
  const [items, setItems] = useState<Subscription[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const { value: links, show: setLinks, close: closeLinks, ...linksModal } = useModalState<Subscription>()
  const { value: preview, show: setPreview, close: closePreview, ...previewModal } = useModalState<Subscription>()
  const { value: stats, show: setStats, close: closeStats, ...statsModal } = useModalState<Subscription>()
  const [targets, setTargets] = useState<Target[]>([])
  const [targetsError, setTargetsError] = useState('')

  useEffect(() => {
    if (location.state?.createSubscription === true) {
      navigate({ pathname: '/subscriptions/new', search: location.search }, { replace: true, state: null })
    }
  }, [location.search, location.state, navigate])

  const load = useCallback(async () => {
    setLoading(true)
    setError('')
    try {
      setItems(await subscriptionApi.list())
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    let active = true
    void subscriptionApi
      .list()
      .then((next) => { if (active) setItems(next) })
      .catch((reason) => { if (active) setError(reason instanceof Error ? reason.message : String(reason)) })
      .finally(() => { if (active) setLoading(false) })
    return () => { active = false }
  }, [])

  useEffect(() => {
    let active = true
    void subscriptionApi
      .targets()
      .then((next) => { if (active) setTargets(next) })
      .catch((reason) => { if (active) setTargetsError(reason instanceof Error ? reason.message : String(reason)) })
    return () => { active = false }
  }, [])

  const openEditor = (targetId: string | null) =>
    navigate({ pathname: targetId ? `/subscriptions/${targetId}` : '/subscriptions/new', search: location.search })

  const remove = async (id: string) => {
    try {
      await subscriptionApi.remove(id)
      toast.success(t('common.deleted'))
      await load()
    } catch (reason) {
      toast.error(reason instanceof Error ? reason.message : String(reason))
    }
  }

  const actions = (item: Subscription) => (
    <div className="flex flex-wrap items-center gap-1">
      <Button
        size="small"
        variant="ghost"
        icon={<Link2 size={15} />}
        aria-label={t('configs.linkAction', { name: item.remark || t('configs.unnamed') })}
        title={t('links.title', { name: item.remark || t('configs.unnamed') })}
        onClick={() => setLinks(item)}
      />
      <Button
        size="small"
        variant="ghost"
        icon={<BarChart3 size={15} />}
        aria-label={t('configs.statsAction', { name: item.remark || t('configs.unnamed') })}
        title={t('stats.title', { name: item.remark || t('configs.unnamed') })}
        onClick={() => setStats(item)}
      />
      <Button
        size="small"
        variant="ghost"
        icon={<Eye size={15} />}
        aria-label={t('configs.previewAction', { name: item.remark || t('configs.unnamed') })}
        title={t('preview.title', { name: item.remark || t('configs.unnamed') })}
        disabled={targets.length === 0}
        onClick={() => setPreview(item)}
      />
      {item.canEdit ? (
        <Button
          size="small"
          variant="ghost"
          icon={<Edit3 size={15} />}
          aria-label={t('configs.editAction', { name: item.remark || t('configs.unnamed') })}
          title={t('configs.edit')}
          onClick={() => openEditor(item.id)}
        />
      ) : null}
      {item.canDelete ? (
        <Popconfirm
          title={t('configs.deleteTitle')}
          description={t('configs.deleteDetail')}
          okText={t('common.delete')}
          cancelText={t('common.cancel')}
          onConfirm={() => remove(item.id)}
          okType="danger"
        >
          <Button
            size="small"
            variant="ghost"
            danger
            icon={<Trash2 size={15} />}
            aria-label={t('configs.deleteAction', { name: item.remark || t('configs.unnamed') })}
            title={t('common.delete')}
          />
        </Popconfirm>
      ) : null}
    </div>
  )

  return (
    <section aria-labelledby="subscriptions-title" className="space-y-5">
      <PageTitle title={<span id="subscriptions-title">{t('configs.title')}</span>} detail={t('configs.subtitle')}>
        <Button variant="primary" icon={<Plus size={16} />} onClick={() => openEditor(null)}>
          {t('configs.new')}
        </Button>
      </PageTitle>

      {error ? (
        <Card>
          <p role="alert" className="text-sm text-red-600">{error}</p>
          <Button size="small" className="mt-3" onClick={() => void load()}>{t('common.retry')}</Button>
        </Card>
      ) : null}
      {targetsError ? <p role="alert" className="text-sm text-red-600">{t('configs.outputLoadFailed', { reason: targetsError })}</p> : null}

      <div className="space-y-3 md:hidden">
        {loading ? <Card><p className="text-sm text-[var(--muted)]">{t('configs.loading')}</p></Card> : null}
        {!loading && !error && items.length === 0 ? (
          <EmptyState title={t('configs.empty')} action={<Button icon={<Plus size={15} />} onClick={() => openEditor(null)}>{t('configs.new')}</Button>} />
        ) : null}
        {items.map((item) => (
          <Card key={item.id} className="space-y-3">
            <div className="flex items-start justify-between gap-2">
              <button type="button" className="min-w-0 truncate text-left font-semibold hover:text-[var(--accent-text)]" onClick={() => openEditor(item.id)}>
                {item.remark || t('configs.unnamed')}
              </button>
              <span className="shrink-0 text-xs text-[var(--muted)] tabular-nums">
                {t('configs.recentNodesValue', { count: number(item.cachedNodeCount) })}
              </span>
            </div>
            <p className="text-xs text-[var(--muted)]">
              {item.creator.name} · {t('configs.accessCountValue', { count: number(item.accessCount) })} · {date(item.updatedAt)}
            </p>
            {actions(item)}
          </Card>
        ))}
      </div>

      <div className="hidden md:block">
        <Table<Subscription>
          rowKey="id"
          loading={loading}
          pagination={false}
          scroll={{ x: 1020 }}
          dataSource={items}
          locale={{
            emptyText: (
              <EmptyState
                className="border-0"
                title={t('configs.empty')}
                action={<Button icon={<Plus size={15} />} onClick={() => openEditor(null)}>{t('configs.new')}</Button>}
              />
            ),
          }}
          columns={[
            {
              title: t('configs.remark'),
              width: 255,
              minWidth: 255,
              ellipsis: true,
              sorter: (left, right) =>
                compareText(left.remark || t('configs.unnamed'), right.remark || t('configs.unnamed')),
              render: (_, item) => (
                <Tooltip title={item.remark || t('configs.unnamed')}>
                  <button
                    type="button"
                    className="block max-w-full truncate text-left font-medium text-[var(--text)] transition-colors hover:text-[var(--accent-text)]"
                    onClick={() => openEditor(item.id)}
                  >
                    {item.remark || t('configs.unnamed')}
                  </button>
                </Tooltip>
              ),
            },
            {
              title: t('configs.creator'),
              width: 160,
              minWidth: 160,
              ellipsis: true,
              sorter: (left, right) => compareText(left.creator.name, right.creator.name),
              render: (_, item) => (
                <Tooltip title={item.creator.name}>
                  <span className="block truncate text-[var(--muted)]">{item.creator.name}</span>
                </Tooltip>
              ),
            },
            {
              title: t('configs.recentNodes'),
              width: 125,
              minWidth: 125,
              className: 'whitespace-nowrap tabular-nums',
              sorter: (left, right) => left.cachedNodeCount - right.cachedNodeCount,
              render: (_, item) => number(item.cachedNodeCount),
            },
            {
              title: t('configs.accessCount'),
              width: 110,
              minWidth: 110,
              className: 'whitespace-nowrap tabular-nums',
              sorter: (left, right) => left.accessCount - right.accessCount,
              render: (_, item) => number(item.accessCount),
            },
            {
              title: t('configs.updatedAt'),
              width: 180,
              minWidth: 180,
              className: 'whitespace-nowrap text-[var(--muted)] tabular-nums',
              sorter: (left, right) => compareDate(left.updatedAt, right.updatedAt),
              render: (_, item) => date(item.updatedAt),
            },
            {
              title: t('common.actions'),
              width: 190,
              minWidth: 190,
              className: 'whitespace-nowrap',
              render: (_, item) => actions(item),
            },
          ]}
        />
      </div>

      {links ? <SubscriptionLinks {...linksModal} subscription={links} targets={targets} onClose={closeLinks} /> : null}
      {preview ? <SubscriptionPreview {...previewModal} subscription={preview} targets={targets} onClose={closePreview} /> : null}
      {stats ? <SubscriptionStats {...statsModal} subscription={stats} onClose={closeStats} /> : null}
    </section>
  )
}
