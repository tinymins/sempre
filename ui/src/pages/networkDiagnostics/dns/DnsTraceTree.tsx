import { useState } from 'react'
import { AlertTriangle, CheckCircle2, ChevronDown, Circle, Clock, ShieldAlert, XCircle } from 'lucide-react'
import { Button, Tag } from '@acme/components'
import type { DnsProvenance, DnsQueryTrace, DnsTraceNode } from '../../../lib/dnsTraceTypes'

function provenanceMeta(provenance: DnsProvenance, zh: boolean): { label: string; color: 'success' | 'processing' | 'warning' | 'default' } {
  switch (provenance) {
    case 'measured':
      return { label: zh ? '🟢 实测' : '🟢 Measured', color: 'success' }
    case 'log_correlated':
      return { label: zh ? '🔵 日志关联' : '🔵 Log correlated', color: 'processing' }
    case 'rule_inferred':
      return { label: zh ? '🟡 规则推演' : '🟡 Rule inferred', color: 'warning' }
    default:
      return { label: zh ? '⚪ 未观测' : '⚪ Unobserved', color: 'default' }
  }
}

function componentLabel(component: string, zh: boolean): string {
  const map: Record<string, [string, string]> = {
    client: ['客户端响应', 'Client'],
    openwrt_capture: ['OpenWrt 接管', 'OpenWrt Capture'],
    adguard: ['AdGuard Home', 'AdGuard Home'],
    sempre_frontend: ['Sempre 前置 DNS', 'Sempre Frontend'],
    sing_box: ['sing-box DNS', 'sing-box DNS'],
    mihomo: ['Mihomo DNS', 'Mihomo DNS'],
    dnsmasq: ['dnsmasq', 'dnsmasq'],
    upstream: ['上游 DNS', 'Upstream DNS'],
    system_resolver: ['系统 DNS', 'System DNS'],
  }
  return map[component]?.[zh ? 0 : 1] ?? component
}

function StatusDot({ status }: { status: string }) {
  if (status === 'passed') return <CheckCircle2 size={15} className="shrink-0 text-emerald-600 dark:text-emerald-400" />
  if (status === 'failed') return <XCircle size={15} className="shrink-0 text-red-600 dark:text-red-400" />
  if (status === 'warning') return <AlertTriangle size={15} className="shrink-0 text-amber-600 dark:text-amber-400" />
  if (status === 'info') return <Clock size={14} className="shrink-0 text-blue-500" />
  return <Circle size={13} className="shrink-0 text-zinc-400" />
}

function DnsNodeItem({ node, zh, depth = 0 }: { node: DnsTraceNode; zh: boolean; depth?: number }) {
  const [open, setOpen] = useState(depth === 0 && Boolean(node.children?.length))
  const [rawOpen, setRawOpen] = useState(false)
  const prov = provenanceMeta(node.provenance, zh)
  const hasDetails = Boolean(
    node.children?.length || node.rule || node.transport || node.response || node.evidence?.length,
  )

  return (
    <li className="relative">
      <div className={`rounded-lg border border-[var(--border)] bg-[var(--surface)] ${depth > 0 ? 'bg-[var(--surface-hover)]/40' : ''}`}>
        <Button
          variant="unstyled"
          className="w-full !justify-start gap-2.5 px-3 py-2.5 text-left hover:bg-[var(--surface-hover)]"
          aria-expanded={open}
          onClick={() => hasDetails && setOpen(!open)}
        >
          <StatusDot status={node.status} />
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-sm font-medium">{node.title}</span>
              <span className="rounded bg-[var(--surface-hover)] px-1.5 py-0.5 text-[11px] text-[var(--muted)]">
                {componentLabel(node.component, zh)}
              </span>
              <Tag color={prov.color}>{prov.label}</Tag>
              {node.ambiguous ? (
                <Tag color="warning">{zh ? '多候选待确认' : 'Ambiguous'}</Tag>
              ) : null}
              {node.response ? (
                <span className="ml-auto text-xs font-mono text-[var(--muted)]">
                  {node.response.elapsed_ms} ms
                </span>
              ) : null}
            </div>
            <p className="mt-1 break-words text-xs text-[var(--muted)]">{node.detail}</p>

            {node.transport?.proxy_chain?.length ? (
              <div className="mt-1.5 flex flex-wrap items-center gap-1 text-[11px]">
                <span className="text-[var(--muted)]">{zh ? 'DNS 出站代理链：' : 'DNS egress chain:'}</span>
                {node.transport.proxy_chain.map((hop, idx) => (
                  <span key={`${idx}-${hop}`} className="rounded bg-emerald-500/10 px-1.5 py-0.5 text-emerald-700 dark:text-emerald-300">
                    {hop}
                  </span>
                ))}
              </div>
            ) : null}

            {node.response?.answers?.length ? (
              <div className="mt-1.5 flex flex-wrap gap-1.5 text-xs">
                {node.response.answers.map((ans, idx) => (
                  <span
                    key={`${idx}-${ans.value}`}
                    className={`inline-flex items-center gap-1 rounded px-2 py-0.5 font-mono text-[11px] ${
                      ans.is_fake_ip
                        ? 'bg-purple-500/12 text-purple-700 dark:text-purple-300'
                        : 'bg-[var(--surface-hover)] text-[var(--text-primary)]'
                    }`}
                  >
                    <span>{ans.record_type}</span>
                    <span>{ans.value}</span>
                    {ans.ttl !== undefined ? <span className="opacity-70">TTL {ans.ttl}s</span> : null}
                    {ans.is_fake_ip ? <span className="font-sans font-semibold">FakeIP</span> : null}
                  </span>
                ))}
              </div>
            ) : null}
          </div>
          {hasDetails ? (
            <ChevronDown
              size={14}
              className={`shrink-0 text-[var(--muted)] transition-transform ${open ? 'rotate-180' : ''}`}
            />
          ) : null}
        </Button>

        {open && hasDetails ? (
          <div className="space-y-2.5 border-t border-[var(--border)] bg-[var(--surface-hover)]/50 p-3 text-xs">
            {node.rule ? (
              <div className="grid gap-1 sm:grid-cols-[7rem_1fr]">
                <span className="text-[var(--muted)]">{zh ? '判断规则' : 'Rule'}</span>
                <span className="break-all font-mono">
                  {node.rule.source} · {node.rule.expression} → {node.rule.action}
                </span>
              </div>
            ) : null}
            {node.transport ? (
              <div className="grid gap-1 sm:grid-cols-[7rem_1fr]">
                <span className="text-[var(--muted)]">{zh ? '传输上游' : 'Upstream'}</span>
                <span className="break-all font-mono">
                  {node.transport.server} ({node.transport.protocol.toUpperCase()})
                  {node.transport.outbound_tag ? ` · ${node.transport.outbound_tag}` : ''}
                </span>
              </div>
            ) : null}
            {node.children?.length ? (
              <ul className="space-y-2 border-l-2 border-[var(--border)] pl-3">
                {node.children.map((child) => (
                  <DnsNodeItem key={child.id} node={child} zh={zh} depth={depth + 1} />
                ))}
              </ul>
            ) : null}
            {node.evidence?.length ? (
              <div>
                <Button
                  variant="unstyled"
                  className="gap-1 text-[11px] text-[var(--muted)]"
                  onClick={() => setRawOpen(!rawOpen)}
                >
                  <ChevronDown size={12} className={rawOpen ? 'rotate-180' : ''} />
                  {zh ? `查看原始证据 (${node.evidence.length})` : `Raw evidence (${node.evidence.length})`}
                </Button>
                {rawOpen ? (
                  <ul className="mt-1.5 max-h-48 space-y-1 overflow-auto rounded bg-[var(--surface)] p-2 font-mono text-[11px] text-[var(--muted)]">
                    {node.evidence.map((line, i) => (
                      <li key={i} className="break-all">{line}</li>
                    ))}
                  </ul>
                ) : null}
              </div>
            ) : null}
          </div>
        ) : null}
      </div>
    </li>
  )
}

export function DnsTraceTree({ queries, zh }: { queries: DnsQueryTrace[]; zh: boolean }) {
  if (!queries.length) return null
  return (
    <div className="space-y-4">
      {queries.map((q, idx) => (
        <div key={`${q.query_name}-${q.query_type}-${idx}`} className="space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border)] pb-2">
            <div className="flex flex-wrap items-center gap-2">
              <Tag color="processing">{q.query_type}</Tag>
              <span className="font-mono text-sm font-medium">{q.query_name}</span>
              {q.client ? (
                <span className="rounded bg-[var(--surface-hover)] px-2 py-0.5 text-xs text-[var(--muted)]">
                  {zh ? '客户端' : 'Client'}: {q.client}
                </span>
              ) : null}
              {q.final_response ? (
                <Tag color={q.final_response.rcode === 'NOERROR' ? 'success' : 'warning'}>
                  {q.final_response.rcode}
                </Tag>
              ) : null}
            </div>
            {q.elapsed_ms > 0 ? (
              <span className="font-mono text-xs text-[var(--muted)]">{q.elapsed_ms} ms</span>
            ) : null}
          </div>
          <ol className="space-y-2 list-none">
            {q.nodes.map((node) => (
              <DnsNodeItem key={node.id} node={node} zh={zh} />
            ))}
          </ol>
        </div>
      ))}
    </div>
  )
}

export function ProvenanceLegend({ zh }: { zh: boolean }) {
  return (
    <div className="flex flex-wrap items-center gap-2 text-[11px] text-[var(--muted)]">
      <ShieldAlert size={13} className="shrink-0" />
      <span>{zh ? '证据等级：' : 'Evidence provenance:'}</span>
      <span>{zh ? '🟢 实测（本次查询报文）' : '🟢 Measured'}</span>
      <span>·</span>
      <span>{zh ? '🔵 日志关联（组件实时日志）' : '🔵 Log correlated'}</span>
      <span>·</span>
      <span>{zh ? '🟡 规则推演（生效配置计算）' : '🟡 Rule inferred'}</span>
      <span>·</span>
      <span>{zh ? '⚪ 未观测（无权限或未开日志）' : '⚪ Unobserved'}</span>
    </div>
  )
}
