import { useState } from 'react'
import { AlertTriangle, ChevronDown, Info, ShieldAlert } from 'lucide-react'
import { Button, Card, Tag } from '@acme/components'
import type { DnsEntryComparisonRow, DnsTraceFinding } from '../../../lib/dnsTraceTypes'

export function DnsFindingsPanel({ findings, zh }: { findings?: DnsTraceFinding[]; zh: boolean }) {
  const [expandedCode, setExpandedCode] = useState<string | null>(null)
  if (!findings?.length) return null

  return (
    <section className="space-y-2.5" aria-label={zh ? 'DNS 泄漏与异常分析' : 'DNS leak and anomaly analysis'}>
      <h3 className="text-sm font-semibold">
        {zh ? `发现 ${findings.length} 项 DNS 链路提示` : `${findings.length} DNS path findings`}
      </h3>
      {findings.map((item, idx) => {
        const key = `${item.code}-${idx}`
        const isErr = item.severity === 'error'
        const isWarn = item.severity === 'warning'
        const open = expandedCode === key
        return (
          <Card
            key={key}
            className={`!rounded-lg ${
              isErr ? '!border-red-500/45' : isWarn ? '!border-amber-500/45' : '!border-blue-500/35'
            }`}
            bodyStyle={{ padding: '0.85rem 1rem' }}
          >
            <div className="flex items-start gap-2.5">
              {isErr ? (
                <ShieldAlert size={17} className="mt-0.5 shrink-0 text-red-600" />
              ) : isWarn ? (
                <AlertTriangle size={17} className="mt-0.5 shrink-0 text-amber-600" />
              ) : (
                <Info size={17} className="mt-0.5 shrink-0 text-blue-500" />
              )}
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-sm font-medium">{item.title}</span>
                  <code className="rounded bg-[var(--surface-hover)] px-1.5 py-0.5 text-[11px] text-[var(--muted)]">
                    {item.code}
                  </code>
                </div>
                <p className="mt-1 break-words text-xs text-[var(--muted)]">{item.detail}</p>
                {item.evidence?.length ? (
                  <div className="mt-2">
                    <Button
                      variant="unstyled"
                      className="gap-1 text-[11px] text-[var(--muted)]"
                      onClick={() => setExpandedCode(open ? null : key)}
                    >
                      <ChevronDown size={12} className={open ? 'rotate-180' : ''} />
                      {zh ? '查看判定依据' : 'View evidence'}
                    </Button>
                    {open ? (
                      <ul className="mt-1.5 space-y-1 rounded bg-[var(--surface-hover)] p-2 font-mono text-[11px] text-[var(--muted)]">
                        {item.evidence.map((ev, i) => (
                          <li key={i} className="break-all">{ev}</li>
                        ))}
                      </ul>
                    ) : null}
                  </div>
                ) : null}
              </div>
            </div>
          </Card>
        )
      })}
    </section>
  )
}

export function DnsComparisonTable({ rows, zh }: { rows?: DnsEntryComparisonRow[]; zh: boolean }) {
  if (!rows?.length) return null
  return (
    <section className="space-y-2.5" aria-label={zh ? '多入口并行实测对比' : 'Multi-entrypoint comparison'}>
      <div>
        <h3 className="text-sm font-semibold">{zh ? '多入口独立实测对比' : 'Multi-Entrypoint Probe Comparison'}</h3>
        <p className="text-xs text-[var(--muted)]">
          {zh
            ? '分别向各组件入口直接发送相同查询，用于快速锁定异常发生在哪一层（独立探测，与上方单次业务请求分开统计）。'
            : 'Directly probes each DNS layer independently to isolate which component fails or alters answers.'}
        </p>
      </div>
      <div className="overflow-x-auto rounded-lg border border-[var(--border)]">
        <table className="w-full text-left text-xs">
          <thead className="border-b border-[var(--border)] bg-[var(--surface-hover)] text-[var(--muted)]">
            <tr>
              <th className="px-3 py-2 font-medium">{zh ? '解析入口' : 'Entrypoint'}</th>
              <th className="px-3 py-2 font-medium">{zh ? '状态' : 'Status'}</th>
              <th className="px-3 py-2 font-medium">{zh ? '返回结果' : 'Answers'}</th>
              <th className="px-3 py-2 text-right font-medium">{zh ? '耗时' : 'Latency'}</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-[var(--border)]">
            {rows.map((row) => (
              <tr key={`${row.entry_id}-${row.query_type}`}>
                <td className="px-3 py-2.5">
                  <div className="font-medium">{row.label}</div>
                  <div className="font-mono text-[11px] text-[var(--muted)]">{row.endpoint}</div>
                </td>
                <td className="px-3 py-2.5">
                  <Tag color={row.status === 'passed' ? 'success' : 'error'}>{row.rcode}</Tag>
                </td>
                <td className="px-3 py-2.5 font-mono">
                  {row.error ? (
                    <span className="font-sans text-red-600 dark:text-red-400">{row.error}</span>
                  ) : row.answers.length ? (
                    <div className="flex flex-wrap gap-1">
                      {row.answers.map((a, i) => (
                        <span
                          key={`${i}-${a.value}`}
                          className={`rounded px-1.5 py-0.5 ${
                            a.is_fake_ip
                              ? 'bg-purple-500/12 text-purple-700 dark:text-purple-300'
                              : 'bg-[var(--surface-hover)]'
                          }`}
                        >
                          {a.value}{a.is_fake_ip ? ' (FakeIP)' : ''}
                        </span>
                      ))}
                    </div>
                  ) : (
                    <span className="font-sans text-[var(--muted)]">{zh ? '空记录' : 'Empty'}</span>
                  )}
                </td>
                <td className="px-3 py-2.5 text-right font-mono">{row.elapsed_ms} ms</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  )
}
