import { useMemo } from 'react'
import { Button, Tag } from '@acme/components'
import {
  EDGE_SEMANTICS,
  type TopologyEdge,
  type TopologyNode,
  type TopologyScenario,
  type TopologySelection,
  type TopologyViewMode,
} from './types'

const CARD_W = 216
const CARD_H = 114
const COL_GAP = 104
const ROW_GAP = 28
const PAD_X = 24
const PAD_TOP = 52
const PAD_BOTTOM = 28

const TIER_TITLES: Record<number, [string, string]> = {
  0: ['请求来源', 'Request Sources'],
  1: ['系统 / 透明接管', 'System / Capture'],
  2: ['前置过滤与分流', 'Frontend Filter'],
  3: ['核心与本地解析', 'Core & Local DNS'],
  4: ['上游出口与地址池', 'Upstreams & Pool'],
}

interface PositionedNode {
  node: TopologyNode
  col: number
  x: number
  y: number
}

export function TopologyCanvas({
  nodes,
  edges,
  viewMode,
  scenario,
  selection,
  onSelect,
  zh,
}: {
  nodes: TopologyNode[]
  edges: TopologyEdge[]
  viewMode: TopologyViewMode
  scenario: TopologyScenario
  selection: TopologySelection | null
  onSelect: (sel: TopologySelection) => void
  zh: boolean
}) {
  const layout = useMemo(() => {
    const visibleNodes = nodes.filter((n) => viewMode === 'detailed' || n.simple_visible)
    const tiers = Array.from(new Set(visibleNodes.map((n) => n.tier))).sort((a, b) => a - b)
    const columns = tiers.map((tier) => visibleNodes.filter((n) => n.tier === tier))
    const maxRows = Math.max(1, ...columns.map((c) => c.length))
    const contentH = maxRows * CARD_H + (maxRows - 1) * ROW_GAP
    const canvasH = PAD_TOP + contentH + PAD_BOTTOM
    const canvasW =
      PAD_X * 2 + columns.length * CARD_W + Math.max(0, columns.length - 1) * COL_GAP

    const positioned = new Map<string, PositionedNode>()
    columns.forEach((colNodes, colIdx) => {
      const colH = colNodes.length * CARD_H + (colNodes.length - 1) * ROW_GAP
      const startY = PAD_TOP + Math.round((contentH - colH) / 2)
      const x = PAD_X + colIdx * (CARD_W + COL_GAP)
      colNodes.forEach((node, rowIdx) => {
        positioned.set(node.id, {
          node,
          col: colIdx,
          x,
          y: startY + rowIdx * (CARD_H + ROW_GAP),
        })
      })
    })

    const visibleEdges = edges.filter(
      (e) =>
        (viewMode === 'detailed' || e.simple_visible) &&
        positioned.has(e.from) &&
        positioned.has(e.to),
    )
    return { tiers, positioned, visibleEdges, canvasW, canvasH }
  }, [nodes, edges, viewMode])

  return (
    <div className="overflow-x-auto rounded-xl border border-[var(--border)] bg-[var(--surface-hover)]/25">
      <div
        className="relative select-none"
        style={{ width: `${layout.canvasW}px`, height: `${layout.canvasH}px` }}
      >
        {layout.tiers.map((tier, colIdx) => (
          <div
            key={tier}
            className="absolute top-3 text-center text-[11px] font-semibold uppercase tracking-wider text-[var(--muted)]"
            style={{ left: `${PAD_X + colIdx * (CARD_W + COL_GAP)}px`, width: `${CARD_W}px` }}
          >
            {TIER_TITLES[tier]?.[zh ? 0 : 1] ?? `Tier ${tier}`}
          </div>
        ))}

        <svg
          width={layout.canvasW}
          height={layout.canvasH}
          className="pointer-events-none absolute inset-0"
          aria-label={zh ? 'DNS 架构连线图' : 'DNS topology edges'}
        >
          <defs>
            {Object.entries(EDGE_SEMANTICS).map(([key, style]) => (
              <marker
                key={key}
                id={`topo-arrow-${key}`}
                viewBox="0 0 10 10"
                refX="8.5"
                refY="5"
                markerWidth="6"
                markerHeight="6"
                orient="auto-start-reverse"
              >
                <path d="M 0 1.5 L 9 5 L 0 8.5 z" fill={style.stroke} />
              </marker>
            ))}
          </defs>

          {layout.visibleEdges.map((edge) => {
            const from = layout.positioned.get(edge.from)!
            const to = layout.positioned.get(edge.to)!
            const geom = computeEdgeGeometry(from, to)
            const style = EDGE_SEMANTICS[edge.semantic] ?? EDGE_SEMANTICS.primary
            const matchesScenario = scenario === 'all' || edge.scenarios.includes(scenario)
            const isSelected = selection?.kind === 'edge' && selection.id === edge.id
            const dimmed = !matchesScenario || (!edge.active && scenario === 'all' && !isSelected)
            const opacity = !matchesScenario ? 0.16 : dimmed ? 0.45 : 1

            return (
              <g
                key={edge.id}
                style={{ opacity }}
                className="pointer-events-auto cursor-pointer transition-opacity"
                onClick={() => onSelect({ kind: 'edge', id: edge.id })}
              >
                <path d={geom.d} fill="none" stroke="transparent" strokeWidth={16} />
                <path
                  d={geom.d}
                  fill="none"
                  stroke={style.stroke}
                  strokeWidth={isSelected ? 3.2 : 2.2}
                  strokeDasharray={style.dash ?? (edge.active ? undefined : '5 4')}
                  markerEnd={`url(#topo-arrow-${EDGE_SEMANTICS[edge.semantic] ? edge.semantic : 'primary'})`}
                />
                <g transform={`translate(${geom.mx}, ${geom.my})`}>
                  <rect
                    x={-54}
                    y={-10}
                    width={108}
                    height={20}
                    rx={6}
                    className="fill-[var(--surface)] stroke-[var(--border)]"
                    strokeWidth={isSelected ? 1.5 : 1}
                  />
                  <text
                    textAnchor="middle"
                    dominantBaseline="central"
                    className="fill-[var(--text)] text-[10px] font-medium"
                  >
                    {truncateText(zh ? edge.label : edge.label_en, 15)}
                  </text>
                </g>
              </g>
            )
          })}
        </svg>

        {Array.from(layout.positioned.values()).map(({ node, x, y }) => {
          const matchesScenario = scenario === 'all' || node.scenarios.includes(scenario)
          const isSelected = selection?.kind === 'node' && selection.id === node.id
          return (
            <div
              key={node.id}
              style={{
                left: `${x}px`,
                top: `${y}px`,
                width: `${CARD_W}px`,
                height: `${CARD_H}px`,
                opacity: matchesScenario ? 1 : 0.22,
              }}
              className="absolute transition-opacity"
            >
              <Button
                variant="unstyled"
                onClick={() => onSelect({ kind: 'node', id: node.id })}
                className={`flex h-full w-full !flex-col !items-stretch !justify-between rounded-xl border bg-[var(--surface)] p-3 text-left shadow-xs transition-all ${
                  isSelected
                    ? 'border-emerald-600 ring-2 ring-emerald-500/25 dark:border-emerald-400'
                    : 'border-[var(--border)] hover:border-emerald-500/60'
                }`}
              >
                <div className="w-full min-w-0">
                  <div className="flex items-center justify-between gap-1.5">
                    <span className="inline-flex items-center gap-1.5 text-xs font-semibold">
                      <span className={`size-2 shrink-0 rounded-full ${statusDotClass(node.status)}`} />
                      <span className="truncate">{zh ? node.title : node.title_en}</span>
                    </span>
                    <StatusMiniTag status={node.status} zh={zh} />
                  </div>
                  <p className="mt-1 truncate font-mono text-[11px] text-[var(--muted)]" title={node.subtitle}>
                    {node.subtitle}
                  </p>
                </div>

                {node.metrics.length > 0 ? (
                  <div className="flex flex-wrap items-center gap-1 pt-1">
                    {node.metrics.slice(0, 2).map((m) => (
                      <span
                        key={m.label}
                        className="max-w-full truncate rounded bg-[var(--surface-hover)] px-1.5 py-0.5 text-[10px] text-[var(--muted)]"
                      >
                        {zh ? m.label : m.label_en}: <strong className="text-[var(--text)]">{m.value}</strong>
                      </span>
                    ))}
                  </div>
                ) : (
                  <span className="truncate text-[10px] text-[var(--muted)]">
                    {node.rules_summary[0] ?? ''}
                  </span>
                )}
              </Button>
            </div>
          )
        })}
      </div>
    </div>
  )
}

function computeEdgeGeometry(from: PositionedNode, to: PositionedNode) {
  if (from.col === to.col) {
    const down = to.y >= from.y
    const x1 = from.x + CARD_W / 2
    const y1 = down ? from.y + CARD_H : from.y
    const x2 = to.x + CARD_W / 2
    const y2 = down ? to.y : to.y + CARD_H
    return {
      d: `M ${x1} ${y1} L ${x2} ${y2}`,
      mx: (x1 + x2) / 2 + 58,
      my: (y1 + y2) / 2,
    }
  }
  const x1 = from.x + CARD_W
  const y1 = from.y + CARD_H / 2
  const x2 = to.x
  const y2 = to.y + CARD_H / 2
  const dx = Math.max(44, Math.abs(x2 - x1) * 0.45)
  return {
    d: `M ${x1} ${y1} C ${x1 + dx} ${y1}, ${x2 - dx} ${y2}, ${x2} ${y2}`,
    mx: (x1 + x2) / 2,
    my: (y1 + y2) / 2 - (Math.abs(y2 - y1) < 8 ? 14 : 0),
  }
}

function statusDotClass(status: string) {
  if (status === 'healthy') return 'bg-emerald-500'
  if (status === 'degraded') return 'bg-amber-500'
  if (status === 'error') return 'bg-rose-500'
  return 'bg-zinc-400'
}

function StatusMiniTag({ status, zh }: { status: string; zh: boolean }) {
  const map: Record<string, { color: 'success' | 'warning' | 'error' | 'default'; zh: string; en: string }> = {
    healthy: { color: 'success', zh: '正常', en: 'OK' },
    degraded: { color: 'warning', zh: '降级', en: 'Degraded' },
    error: { color: 'error', zh: '异常', en: 'Error' },
    bypassed: { color: 'default', zh: '绕过', en: 'Bypass' },
    inactive: { color: 'default', zh: '未运行', en: 'Off' },
  }
  const item = map[status] ?? map.inactive
  return <Tag color={item.color} className="!m-0 !px-1.5 !py-0 !text-[10px]">{zh ? item.zh : item.en}</Tag>
}

function truncateText(value: string, maxLen: number) {
  return value.length <= maxLen ? value : `${value.slice(0, maxLen - 1)}…`
}
