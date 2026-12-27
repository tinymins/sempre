import { useEffect, useId, useState } from 'react'
import { ChevronDown } from 'lucide-react'
import { Button, Tag } from '@acme/components'
import { api } from '../../../lib/api'
import type { DnsTraceReport } from '../../../lib/dnsTraceTypes'
import type { Session } from '../../../lib/types'
import { DnsTraceTree } from './DnsTraceTree'

export function DnsRulePreviewPanel({
  target,
  queryTypes,
  entry,
  customDns,
  session,
  zh,
  expanded,
  onToggle,
}: {
  target: string
  queryTypes: string[]
  entry: string
  customDns: string
  session: Session | null
  zh: boolean
  expanded: boolean
  onToggle: () => void
}) {
  const [state, setState] = useState<{ key: string; report?: DnsTraceReport; error?: string } | null>(null)
  const detailId = useId()
  const trimmed = target.trim()
  const customTrimmed = entry === 'custom' ? customDns.trim() : ''
  const reqKey = `${trimmed}|${queryTypes.join(',')}|${entry}|${customTrimmed}`

  useEffect(() => {
    if (!session || !trimmed) return
    const controller = new AbortController()
    const timer = window.setTimeout(() => {
      void api<DnsTraceReport>(session, '/network/diagnostics/dns/preview', {
        method: 'POST',
        body: JSON.stringify({
          target: trimmed,
          query_types: queryTypes,
          entry,
          custom_dns: customTrimmed,
        }),
        signal: controller.signal,
      })
        .then((report) => {
          if (!controller.signal.aborted) setState({ key: reqKey, report })
        })
        .catch((err) => {
          if (!controller.signal.aborted) {
            setState({ key: reqKey, error: err instanceof Error ? err.message : String(err) })
          }
        })
    }, 300)
    return () => {
      window.clearTimeout(timer)
      controller.abort()
    }
  }, [reqKey, trimmed, queryTypes, entry, customTrimmed, session])

  const current = state?.key === reqKey ? state : null

  return (
    <section
      className="mt-4 rounded-lg border border-dashed border-[var(--border)]"
      aria-label={zh ? 'DNS 规则树预览' : 'DNS rule tree preview'}
    >
      <Button
        variant="unstyled"
        className="w-full !justify-start gap-2 px-3 py-3 text-left"
        aria-expanded={expanded}
        aria-controls={detailId}
        onClick={onToggle}
      >
        <span className="text-sm font-medium">{zh ? 'DNS 规则树预览' : 'DNS Rule Preview'}</span>
        <Tag color="warning">{zh ? '🟡 规则推演 · 不产生真实查询' : '🟡 Rule simulation · 0 packets sent'}</Tag>
        <ChevronDown
          size={15}
          className={`ml-auto shrink-0 text-[var(--muted)] transition-transform ${expanded ? 'rotate-180' : ''}`}
        />
      </Button>
      {expanded ? (
        <div id={detailId} className="border-t border-dashed border-[var(--border)] p-3">
          <p className="mb-3 text-xs text-[var(--muted)]">
            {zh
              ? '读取当前生效配置（接管规则 / AdGuard Home / sing-box / dnsmasq / 前置 DNS）逐条推演理论路径；缓存、订阅过滤清单及 GeoIP 响应依赖项需点击「开始测试」实测确认。'
              : 'Evaluates active DNS configuration rules without sending network packets. Cache hits and response-IP predicates require an active test.'}
          </p>
          {current?.error ? (
            <p className="text-xs text-amber-600">{current.error}</p>
          ) : current?.report ? (
            <DnsTraceTree queries={current.report.queries} zh={zh} />
          ) : (
            <p className="text-xs text-[var(--muted)]">
              {trimmed
                ? (zh ? '正在推演 DNS 规则树…' : 'Evaluating DNS rule tree…')
                : (zh ? '输入域名或 URL 查看 DNS 规则推演。' : 'Enter a domain or URL to preview DNS rules.')}
            </p>
          )}
        </div>
      ) : null}
    </section>
  )
}
