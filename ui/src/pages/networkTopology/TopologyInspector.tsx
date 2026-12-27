import { ArrowRight, ScanSearch, Settings2 } from 'lucide-react'
import { useNavigate } from 'react-router-dom'
import { Button, Card, Tag } from '@acme/components'
import {
  EDGE_SEMANTICS,
  type NetworkTopologyData,
  type TopologyEdge,
  type TopologyNode,
  type TopologySelection,
} from './types'

export function TopologyInspector({
  topology,
  selection,
  onSelect,
  zh,
}: {
  topology: NetworkTopologyData
  selection: TopologySelection | null
  onSelect: (sel: TopologySelection) => void
  zh: boolean
}) {
  const navigate = useNavigate()

  if (selection?.kind === 'edge') {
    const edge = topology.edges.find((e) => e.id === selection.id)
    if (edge) {
      return <EdgeInspectorCard topology={topology} edge={edge} onSelect={onSelect} zh={zh} />
    }
  }

  const node: TopologyNode | undefined =
    (selection?.kind === 'node'
      ? topology.nodes.find((n) => n.id === selection.id)
      : undefined) ??
    topology.nodes.find((n) => n.kind === 'frontend') ??
    topology.nodes.find((n) => n.kind === 'takeover') ??
    topology.nodes[0]

  if (!node) return null

  const incoming = topology.edges.filter((e) => e.to === node.id)
  const outgoing = topology.edges.filter((e) => e.from === node.id)
  const nodeIssues = topology.issues.filter((i) => i.node_id === node.id)

  return (
    <Card className="!rounded-xl" bodyStyle={{ padding: '1rem' }}>
      <div className="space-y-4">
        <div>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="font-mono text-[11px] text-[var(--muted)]">{node.id}</span>
            <Tag
              color={
                node.status === 'healthy'
                  ? 'success'
                  : node.status === 'degraded'
                    ? 'warning'
                    : node.status === 'error'
                      ? 'error'
                      : 'default'
              }
            >
              {node.status}
            </Tag>
          </div>
          <h2 className="mt-1 text-base font-semibold">{zh ? node.title : node.title_en}</h2>
          <p className="mt-0.5 break-all font-mono text-xs text-[var(--muted)]">{node.subtitle}</p>
        </div>

        <div className="flex flex-wrap gap-2">
          {node.debug_entry ? (
            <Button
              size="small"
              variant="primary"
              icon={<ScanSearch size={14} />}
              onClick={() =>
                navigate(`/network-diagnostics?tab=dns&entry=${encodeURIComponent(node.debug_entry!)}`)
              }
            >
              {zh ? '从这里调试' : 'Debug from here'}
            </Button>
          ) : null}
          {node.config_route ? (
            <Button
              size="small"
              icon={<Settings2 size={14} />}
              onClick={() => navigate(node.config_route!)}
            >
              {zh ? '查看配置' : 'View config'}
            </Button>
          ) : null}
        </div>

        {node.metrics.length > 0 ? (
          <div className="grid grid-cols-2 gap-2">
            {node.metrics.map((m) => (
              <div
                key={m.label}
                className="rounded-lg border border-[var(--border)] bg-[var(--surface-hover)]/40 px-2.5 py-2"
              >
                <div className="text-[11px] text-[var(--muted)]">{zh ? m.label : m.label_en}</div>
                <div className="mt-0.5 truncate text-xs font-semibold">{m.value}</div>
              </div>
            ))}
          </div>
        ) : null}

        {node.rules_summary.length > 0 ? (
          <div>
            <h3 className="mb-1.5 text-xs font-semibold text-[var(--muted)]">
              {zh ? '生效规则与职责' : 'Active Rules & Role'}
            </h3>
            <ul className="space-y-1.5 text-xs">
              {node.rules_summary.map((line) => (
                <li
                  key={line}
                  className="break-words rounded-md bg-[var(--surface-hover)]/50 px-2.5 py-1.5"
                >
                  {line}
                </li>
              ))}
            </ul>
          </div>
        ) : null}

        {nodeIssues.length > 0 ? (
          <div className="space-y-1.5">
            <h3 className="text-xs font-semibold text-amber-600">
              {zh ? '关联拓扑告警' : 'Related Alerts'}
            </h3>
            {nodeIssues.map((iss) => (
              <div
                key={iss.code}
                className="rounded-lg border border-amber-500/40 bg-amber-500/10 p-2.5 text-xs"
              >
                <div className="font-semibold">{zh ? iss.title : iss.title_en}</div>
                <p className="mt-1 text-[var(--muted)]">{iss.detail}</p>
              </div>
            ))}
          </div>
        ) : null}

        {outgoing.length > 0 || incoming.length > 0 ? (
          <div className="space-y-2 border-t border-[var(--border)] pt-3">
            <h3 className="text-xs font-semibold text-[var(--muted)]">
              {zh ? '上下游流向（点击切换）' : 'Connected Flows'}
            </h3>
            <div className="space-y-1">
              {incoming.map((e) => (
                <Button
                  key={e.id}
                  variant="unstyled"
                  onClick={() => onSelect({ kind: 'edge', id: e.id })}
                  className="flex w-full !justify-between rounded-md px-2 py-1 text-xs hover:bg-[var(--surface-hover)]"
                >
                  <span className="truncate font-mono text-[11px] text-[var(--muted)]">
                    {e.from} →
                  </span>
                  <span className="truncate font-medium">{zh ? e.label : e.label_en}</span>
                </Button>
              ))}
              {outgoing.map((e) => (
                <Button
                  key={e.id}
                  variant="unstyled"
                  onClick={() => onSelect({ kind: 'edge', id: e.id })}
                  className="flex w-full !justify-between rounded-md px-2 py-1 text-xs hover:bg-[var(--surface-hover)]"
                >
                  <span className="truncate font-medium">{zh ? e.label : e.label_en}</span>
                  <span className="inline-flex items-center gap-1 font-mono text-[11px] text-[var(--muted)]">
                    <ArrowRight size={11} /> {e.to}
                  </span>
                </Button>
              ))}
            </div>
          </div>
        ) : null}
      </div>
    </Card>
  )
}

function EdgeInspectorCard({
  topology,
  edge,
  onSelect,
  zh,
}: {
  topology: NetworkTopologyData
  edge: TopologyEdge
  onSelect: (sel: TopologySelection) => void
  zh: boolean
}) {
  const fromNode = topology.nodes.find((n) => n.id === edge.from)
  const toNode = topology.nodes.find((n) => n.id === edge.to)
  const sem = EDGE_SEMANTICS[edge.semantic] ?? EDGE_SEMANTICS.primary
  return (
    <Card className="!rounded-xl" bodyStyle={{ padding: '1rem' }}>
      <div className="space-y-3">
        <div className="flex items-center justify-between gap-2">
          <Tag color={edge.active ? 'success' : 'default'}>
            {edge.active ? (zh ? '当前生效路径' : 'Active path') : (zh ? '备选 / 未激活' : 'Standby')}
          </Tag>
          <span className="text-xs font-medium" style={{ color: sem.stroke }}>
            {zh ? sem.zh : sem.en}
          </span>
        </div>
        <h2 className="text-base font-semibold">{zh ? edge.label : edge.label_en}</h2>
        <p className="text-xs text-[var(--muted)]">{edge.detail}</p>
        <div className="flex items-center gap-2 pt-1">
          {fromNode ? (
            <Button size="small" onClick={() => onSelect({ kind: 'node', id: fromNode.id })}>
              {zh ? fromNode.title : fromNode.title_en}
            </Button>
          ) : null}
          <ArrowRight size={14} className="shrink-0 text-[var(--muted)]" />
          {toNode ? (
            <Button size="small" onClick={() => onSelect({ kind: 'node', id: toNode.id })}>
              {zh ? toNode.title : toNode.title_en}
            </Button>
          ) : null}
        </div>
      </div>
    </Card>
  )
}
