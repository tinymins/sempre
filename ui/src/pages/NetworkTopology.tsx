import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import {
  AlertTriangle,
  CheckCircle2,
  GitFork,
  History,
  RefreshCw,
  ScanSearch,
  ShieldCheck,
} from 'lucide-react'
import { useNavigate } from 'react-router-dom'
import { Alert, Button, Card, Spinner, Tag, useToast } from '@acme/components'
import { api } from '../lib/api'
import { useI18n } from '../lib/i18n'
import { useSession } from '../lib/session'
import { TopologyCanvas } from './networkTopology/TopologyCanvas'
import { TopologyInspector } from './networkTopology/TopologyInspector'
import {
  EDGE_SEMANTICS,
  SCENARIO_OPTIONS,
  type NetworkTopologyData,
  type TopologyScenario,
  type TopologySelection,
  type TopologyViewMode,
} from './networkTopology/types'

export function NetworkTopology() {
  const { locale } = useI18n()
  const { session } = useSession()
  const navigate = useNavigate()
  const zh = locale === 'zh-CN'

  const [viewMode, setViewMode] = useState<TopologyViewMode>('simple')
  const [scenario, setScenario] = useState<TopologyScenario>('all')
  const [selection, setSelection] = useState<TopologySelection | null>(null)
  const [verifying, setVerifying] = useState(false)
  const toast = useToast()

  const query = useQuery({
    queryKey: ['network', 'topology'],
    queryFn: () => api<NetworkTopologyData>(session!, '/network/topology'),
    enabled: Boolean(session),
    refetchInterval: 10_000,
  })

  if (query.isPending) {
    return (
      <div className="grid min-h-72 place-items-center">
        <Spinner />
      </div>
    )
  }

  if (query.error || !query.data) {
    return (
      <Alert
        type="error"
        showIcon
        message={zh ? '无法加载网络拓扑' : 'Failed to load network topology'}
        description={query.error instanceof Error ? query.error.message : String(query.error ?? '')}
      />
    )
  }

  const topo = query.data
  const visibleScenarios = SCENARIO_OPTIONS.filter(
    (opt) =>
      opt.id === 'all' ||
      topo.edges.some((e) => e.scenarios.includes(opt.id)) ||
      topo.nodes.some((n) => n.scenarios.includes(opt.id)),
  )

  return (
    <div className="space-y-5">
      <div className="rounded-[18px] border border-[var(--border)] bg-[var(--surface)] shadow-[0_10px_35px_#183a2310]">
        <header className="border-b border-[var(--border)] px-4 py-[22px] sm:px-[26px]">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2 text-sm font-medium">
              <span className="grid size-6 place-items-center rounded-[7px] bg-emerald-700 text-white dark:bg-emerald-300 dark:text-emerald-950">
                <GitFork size={14} />
              </span>
              <span>
                Sempre <span className="mx-2 text-[var(--muted)]">/</span>{' '}
                {zh ? '网络拓扑' : 'Network topology'}
              </span>
              <Tag color="default">
                {topo.platform.openwrt
                  ? 'OpenWrt'
                  : `${topo.platform.os} · ${topo.platform.arch}`}
              </Tag>
              {topo.runtime.core ? (
                <Tag color={topo.runtime.state === 'running' ? 'success' : 'default'}>
                  {topo.runtime.core} {topo.runtime.core_version}
                </Tag>
              ) : null}
              {topo.runtime.config_revision ? (
                <span className="font-mono text-xs text-[var(--muted)]">
                  rev:{topo.runtime.config_revision.slice(0, 8)} ({topo.runtime.config_source})
                </span>
              ) : null}
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <div className="inline-flex rounded-lg border border-[var(--border)] bg-[var(--surface-hover)] p-0.5">
                <Button
                  size="small"
                  variant={viewMode === 'simple' ? 'primary' : 'unstyled'}
                  className="!h-7 !px-2.5 text-xs"
                  onClick={() => setViewMode('simple')}
                >
                  {zh ? '简洁视图' : 'Simple'}
                </Button>
                <Button
                  size="small"
                  variant={viewMode === 'detailed' ? 'primary' : 'unstyled'}
                  className="!h-7 !px-2.5 text-xs"
                  onClick={() => setViewMode('detailed')}
                >
                  {zh ? '详细视图' : 'Detailed'}
                </Button>
              </div>
              <Button
                size="small"
                icon={<ShieldCheck size={14} />}
                loading={verifying}
                onClick={() => {
                  if (!session || verifying) return
                  setVerifying(true)
                  void api<{ verified: boolean; detail: string }>(
                    session,
                    '/network/diagnostics/dns/verify-takeover',
                    { method: 'POST', body: '{}' },
                  )
                    .then((res) => {
                      if (res.verified) toast.success(res.detail)
                      else toast.warning(res.detail)
                      return query.refetch()
                    })
                    .catch((err) => toast.error(err instanceof Error ? err.message : String(err)))
                    .finally(() => setVerifying(false))
                }}
              >
                {zh ? '验证接管' : 'Verify Takeover'}
              </Button>
              <Button
                size="small"
                icon={<RefreshCw size={14} className={query.isFetching ? 'motion-safe:animate-spin' : ''} />}
                onClick={() => void query.refetch()}
              >
                {zh ? '刷新' : 'Refresh'}
              </Button>
              <Button
                size="small"
                variant="primary"
                icon={<ScanSearch size={14} />}
                onClick={() => navigate('/network-diagnostics?tab=dns')}
              >
                {zh ? '进入链路调试' : 'Open Diagnostics'}
              </Button>
            </div>
          </div>

          <div className="mt-4 flex flex-wrap items-center justify-between gap-3">
            <div>
              <h1 className="text-[22px] font-medium tracking-tight">
                {zh ? 'DNS 接管与分流架构拓扑' : 'DNS Takeover & Routing Architecture'}
              </h1>
              <p className="mt-1 text-xs text-[var(--muted)]">{topo.takeover.summary}</p>
            </div>
            <TakeoverHealthPills takeover={topo.takeover} zh={zh} />
          </div>

          <div
            className="mt-4 flex flex-wrap items-center gap-1.5"
            role="group"
            aria-label={zh ? '流量场景高亮' : 'Scenario highlight'}
          >
            <span className="mr-1 text-xs text-[var(--muted)]">
              {zh ? '场景路径高亮：' : 'Highlight path:'}
            </span>
            {visibleScenarios.map((opt) => (
              <Button
                key={opt.id}
                size="small"
                variant={scenario === opt.id ? 'primary' : 'default'}
                className="!h-7 !rounded-full !px-3 text-xs"
                onClick={() => setScenario(opt.id)}
              >
                {zh ? opt.zh : opt.en}
              </Button>
            ))}
          </div>
        </header>

        <div className="space-y-4 px-4 py-5 sm:px-[26px]">
          {topo.issues.length > 0 ? (
            <div className="space-y-2">
              {topo.issues.map((issue) => (
                <Alert
                  key={issue.code}
                  type={
                    issue.severity === 'error'
                      ? 'error'
                      : issue.severity === 'warning'
                        ? 'warning'
                        : 'info'
                  }
                  showIcon
                  message={
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="font-medium">{zh ? issue.title : issue.title_en}</span>
                      <div className="flex items-center gap-1.5">
                        {issue.node_id ? (
                          <Button
                            size="small"
                            onClick={() => setSelection({ kind: 'node', id: issue.node_id! })}
                          >
                            {zh ? '定位节点' : 'Focus node'}
                          </Button>
                        ) : null}
                        {issue.fix_route ? (
                          <Button size="small" onClick={() => navigate(issue.fix_route!)}>
                            {zh ? '前往处理' : 'Configure'}
                          </Button>
                        ) : null}
                      </div>
                    </div>
                  }
                  description={issue.detail}
                />
              ))}
            </div>
          ) : null}

          <div className="grid grid-cols-1 gap-4 xl:grid-cols-[minmax(0,1fr)_330px]">
            <div className="min-w-0 space-y-3">
              <TopologyCanvas
                nodes={topo.nodes}
                edges={topo.edges}
                viewMode={viewMode}
                scenario={scenario}
                selection={selection}
                onSelect={setSelection}
                zh={zh}
              />

              <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                <Card className="!rounded-xl" bodyStyle={{ padding: '0.85rem 1rem' }}>
                  <div className="text-xs font-semibold text-[var(--muted)]">
                    {zh ? '连线语义图例' : 'Edge Legend'}
                  </div>
                  <div className="mt-2 flex flex-wrap gap-x-4 gap-y-1.5 text-xs">
                    {Object.entries(EDGE_SEMANTICS).map(([key, item]) => (
                      <span key={key} className="inline-flex items-center gap-1.5">
                        <svg width="22" height="8" aria-hidden="true">
                          <line
                            x1="0"
                            y1="4"
                            x2="22"
                            y2="4"
                            stroke={item.stroke}
                            strokeWidth="2.4"
                            strokeDasharray={item.dash}
                          />
                        </svg>
                        <span>{zh ? item.zh : item.en}</span>
                      </span>
                    ))}
                  </div>
                </Card>

                {topo.original_system_dns.length > 0 ? (
                  <Card className="!rounded-xl" bodyStyle={{ padding: '0.85rem 1rem' }}>
                    <div className="flex items-center gap-1.5 text-xs font-semibold text-[var(--muted)]">
                      <History size={13} />
                      <span>
                        {topo.platform.openwrt
                          ? (zh ? 'WAN 接口获取的上级 DNS (resolv.conf.auto)' : 'WAN DHCP Upstream DNS')
                          : (zh ? '接管前保存的系统原始 DNS（仅用于恢复与绕过，非当前活跃上游）' : 'Pre-Takeover Saved OS DNS (restore only, not active)')}
                      </span>
                    </div>
                    <div className="mt-2 flex flex-wrap gap-1.5">
                      {topo.original_system_dns.map((ns) => (
                        <code
                          key={ns}
                          className="rounded bg-[var(--surface-hover)] px-2 py-0.5 font-mono text-xs"
                        >
                          {ns}
                        </code>
                      ))}
                    </div>
                  </Card>
                ) : null}
              </div>
            </div>

            <TopologyInspector
              topology={topo}
              selection={selection}
              onSelect={setSelection}
              zh={zh}
            />
          </div>
        </div>
      </div>
    </div>
  )
}

function TakeoverHealthPills({
  takeover,
  zh,
}: {
  takeover: NetworkTopologyData['takeover']
  zh: boolean
}) {
  return (
    <div className="flex flex-wrap items-center gap-1.5">
      <Tag color={takeover.configured ? 'success' : 'default'}>
        <span className="inline-flex items-center gap-1">
          <CheckCircle2 size={12} />
          {zh ? '1. 已配置' : '1. Configured'}: {takeover.configured ? (zh ? '是' : 'Yes') : (zh ? '否' : 'No')}
        </span>
      </Tag>
      <Tag color={takeover.component_ready ? 'success' : takeover.configured ? 'warning' : 'default'}>
        <span className="inline-flex items-center gap-1">
          {takeover.component_ready ? <CheckCircle2 size={12} /> : <AlertTriangle size={12} />}
          {zh ? '2. 组件就绪' : '2. Ready'}: {takeover.component_ready ? (zh ? '是' : 'Yes') : (zh ? '否' : 'No')}
        </span>
      </Tag>
      <Tag
        color={
          takeover.verified === true
            ? 'success'
            : takeover.verified === false
              ? 'error'
              : 'default'
        }
      >
        <span className="inline-flex items-center gap-1">
          <ShieldCheck size={12} />
          {zh ? '3. 实测验证' : '3. Verified'}:{' '}
          {takeover.verified === true
            ? (zh ? '已证实' : 'Verified')
            : takeover.verified === false
              ? (zh ? '未通过' : 'Failed')
              : (zh ? '待实测' : 'Pending')}
        </span>
      </Tag>
    </div>
  )
}
