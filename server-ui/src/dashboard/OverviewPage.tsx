import { Button, Card, Empty, PageTitle, Spinner, ToneBadge } from '@acme/components'
import { ArrowRight, BarChart3, Globe2, Library, Network, Plus, Rss, type LucideIcon } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useLocation, useNavigate } from 'react-router-dom'
import { useI18n } from '../i18n/provider'
import type { ServerUser } from '../server-api'
import { dashboardApi, type Overview } from './api'

export function OverviewPage({ user }: { user: ServerUser }) {
  const { t, date, number } = useI18n()
  const navigate = useNavigate()
  const location = useLocation()
  const go = (pathname: string, create = false) =>
    navigate({ pathname, search: location.search }, create ? { state: { createSubscription: true } } : undefined)
  const [overview, setOverview] = useState<Overview | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')

  const load = async () => {
    setLoading(true)
    setError('')
    try {
      setOverview(await dashboardApi.overview())
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    let active = true
    void dashboardApi
      .overview()
      .then((next) => { if (active) setOverview(next) })
      .catch((reason) => { if (active) setError(reason instanceof Error ? reason.message : String(reason)) })
      .finally(() => { if (active) setLoading(false) })
    return () => { active = false }
  }, [])

  return (
    <section className="space-y-6">
      <PageTitle title={t('overview.title')} detail={t('overview.welcome', { name: user.name || user.email })}>
        <ToneBadge tone="success">Sempre Server</ToneBadge>
      </PageTitle>

      {loading ? (
        <Card padding="none" className="grid min-h-44 place-items-center">
          <Spinner />
        </Card>
      ) : null}

      {error ? (
        <Card>
          <p role="alert" className="text-sm text-red-600 dark:text-red-400">{error}</p>
          <Button size="small" className="mt-3" onClick={() => void load()}>{t('common.retry')}</Button>
        </Card>
      ) : null}

      {overview ? (
        <>
          <div className="grid gap-3 sm:grid-cols-3">
            <MetricCard icon={Rss} label={t('overview.totalConfigs')} value={number(overview.totalSubscriptions)} tone="emerald" />
            <MetricCard icon={Network} label={t('overview.activeNodes')} value={number(overview.totalNodes)} tone="cyan" />
            <MetricCard icon={BarChart3} label={t('overview.todayRequests')} value={number(overview.todayRequests)} tone="amber" />
          </div>

          <div className="grid gap-4 lg:grid-cols-[minmax(0,3fr)_minmax(18rem,2fr)]">
            <Card>
              <div className="flex items-start justify-between gap-4">
                <div>
                  <h2 className="text-sm font-semibold">{t('overview.summary')}</h2>
                  <p className="mt-1 text-xs text-[var(--muted)]">{t('overview.recentFive')}</p>
                </div>
                <Button size="small" icon={<ArrowRight size={14} />} onClick={() => go('/subscriptions')}>
                  {t('overview.viewAll')}
                </Button>
              </div>
              <div className="mt-4 divide-y divide-[var(--border)]">
                {overview.topSubscriptions.length === 0 ? (
                  <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description={t('overview.noConfigs')} />
                ) : (
                  overview.topSubscriptions.slice(0, 5).map((item) => (
                    <button
                      key={item.id}
                      type="button"
                      onClick={() => go(`/subscriptions/${item.id}`)}
                      className="flex w-full items-center gap-3 py-3 text-left transition-colors hover:text-[var(--accent-text)]"
                    >
                      <span className="grid size-9 shrink-0 place-items-center rounded-md bg-[var(--accent-subtle)] text-[var(--accent-text)]">
                        <Rss size={16} />
                      </span>
                      <span className="min-w-0 flex-1">
                        <span className="block truncate text-sm font-medium">{item.remark || t('configs.unnamed')}</span>
                        <span className="block truncate text-xs text-[var(--muted)]">{item.creator.name}</span>
                      </span>
                      <span className="shrink-0 text-xs text-[var(--muted)] tabular-nums">
                        {item.lastAccessAt ? date(item.lastAccessAt, { dateStyle: 'short' }) : t('common.never')}
                      </span>
                    </button>
                  ))
                )}
              </div>
            </Card>

            <Card>
              <div>
                <h2 className="text-sm font-semibold">{t('overview.quickActions')}</h2>
                <p className="mt-1 text-xs text-[var(--muted)]">{t('overview.quickHint')}</p>
              </div>
              <div className="mt-3 space-y-1.5">
                <QuickActionRow icon={Plus} text={t('overview.createConfig')} onClick={() => go('/subscriptions/new')} />
                <QuickActionRow icon={Library} text={t('overview.nodesAction')} onClick={() => go('/custom-nodes')} />
                <QuickActionRow icon={Globe2} text={t('overview.proxiesAction')} onClick={() => go('/subscription-proxies')} />
              </div>
            </Card>
          </div>
        </>
      ) : null}
    </section>
  )
}

function MetricCard({
  icon: Icon,
  label,
  value,
  tone,
}: {
  icon: LucideIcon
  label: string
  value: string
  tone: 'emerald' | 'cyan' | 'amber'
}) {
  const colors = {
    emerald: 'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400',
    cyan: 'bg-cyan-500/10 text-cyan-600 dark:text-cyan-400',
    amber: 'bg-amber-500/10 text-amber-600 dark:text-amber-400',
  }
  return (
    <Card padding="none" className="p-4">
      <span className={`grid size-8 place-items-center rounded-md ${colors[tone]}`}>
        <Icon size={17} />
      </span>
      <p className="mt-5 text-xs text-[var(--muted)]">{label}</p>
      <p className="mt-1 text-xl font-semibold tabular-nums">{value}</p>
    </Card>
  )
}

function QuickActionRow({ icon: Icon, text, onClick }: { icon: LucideIcon; text: string; onClick: () => void }) {
  const [title, detail] = text.split(' · ')
  return (
    <button
      type="button"
      onClick={onClick}
      className="flex w-full items-center gap-3 rounded-md p-2.5 text-left transition-colors hover:bg-[var(--surface-hover)]"
    >
      <span className="grid size-9 shrink-0 place-items-center rounded-md bg-[var(--accent-subtle)] text-[var(--accent-text)]">
        <Icon size={16} />
      </span>
      <span className="min-w-0 flex-1">
        <span className="block truncate text-sm font-medium">{title}</span>
        {detail ? <span className="block truncate text-xs text-[var(--muted)]">{detail}</span> : null}
      </span>
      <ArrowRight size={15} className="shrink-0 text-[var(--muted)]" />
    </button>
  )
}
