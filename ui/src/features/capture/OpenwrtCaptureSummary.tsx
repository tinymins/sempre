import { useQuery } from '@tanstack/react-query'
import { ArrowRight, DatabaseZap, Shield, Zap } from 'lucide-react'
import { Link } from 'react-router-dom'
import { Badge, Card } from '../../components/ui'
import { api } from '../../lib/api'
import { useI18n } from '../../lib/i18n'
import { useSession } from '../../lib/session'
import type { CaptureSnapshot } from './types'

export function OpenwrtCaptureSummary() {
  const { locale } = useI18n()
  const { session } = useSession()
  const zh = locale === 'zh-CN'
  const capture = useQuery({
    queryKey: ['capture'],
    queryFn: () => api<CaptureSnapshot>(session!, '/capture'),
    enabled: Boolean(session),
    refetchInterval: 5000,
    retry: false,
  })
  if (!capture.data) return null
  const { settings, status } = capture.data
  const active = status.active === true
  const dnsText = !active
    ? '-'
    : status.dns_fallback
      ? `:${status.dns_port} ← :${status.configured_dns_port}`
      : settings.front_dns_port
        ? `${zh ? '前置' : 'Front'} :${status.dns_port}`
        : `${zh ? '核心' : 'Core'} :${status.dns_port}`
  const offloadOn = active && status.offload === true

  return (
    <Card className="overflow-hidden">
      <div className="grid md:grid-cols-[repeat(3,minmax(0,1fr))_auto] md:divide-x md:divide-[var(--border)]">
        <div className="flex min-w-0 items-center gap-3 p-4 md:p-5">
          <span className="grid size-9 shrink-0 place-items-center rounded-md bg-emerald-500/10 text-emerald-600"><Shield size={18} /></span>
          <div className="min-w-0 flex-1">
            <p className="text-xs text-[var(--muted)]">{zh ? '网关透明接管' : 'Gateway capture'}</p>
            <p className="mt-1 truncate text-sm font-semibold">{active ? `TProxy :${status.tproxy_port}` : (settings.enabled ? (zh ? '等待核心就绪' : 'Waiting for core') : (zh ? '已关闭' : 'Disabled'))}</p>
            <p className="mt-0.5 truncate text-xs text-[var(--muted)]">{active ? `${(status.lan_interfaces ?? []).join(', ') || '-'} · CN ${status.cn_prefixes ?? 0} · ${zh ? '绕过' : 'Bypass'} ${status.bypass_macs ?? 0}` : '-'}</p>
          </div>
          <Badge tone={active ? 'success' : 'warning'}>{active ? (zh ? '生效中' : 'Active') : (zh ? '未生效' : 'Inactive')}</Badge>
        </div>
        <div className="flex min-w-0 items-center gap-3 border-t border-[var(--border)] p-4 md:border-t-0 md:p-5">
          <span className="grid size-9 shrink-0 place-items-center rounded-md bg-cyan-500/10 text-cyan-600"><DatabaseZap size={18} /></span>
          <div className="min-w-0 flex-1">
            <p className="text-xs text-[var(--muted)]">{zh ? 'DNS 重定向' : 'DNS redirect'}</p>
            <p className="mt-1 truncate text-sm font-semibold">{dnsText}</p>
            <p className="mt-0.5 truncate text-xs text-[var(--muted)]">{status.dns_fallback ? (zh ? '前置端口未监听，已自动回退核心 DNS' : 'Front DNS unavailable; using core DNS') : (settings.front_dns_port ? (zh ? '前置过滤 + 故障自动回退' : 'Front DNS with auto-fallback') : (zh ? '直接进入 sing-box DNS' : 'Direct to sing-box DNS'))}</p>
          </div>
          <Badge tone={status.dns_fallback ? 'warning' : active ? 'success' : 'neutral'}>{status.dns_fallback ? (zh ? '已回退' : 'Fallback') : active ? (zh ? '正常' : 'OK') : '-'}</Badge>
        </div>
        <div className="flex min-w-0 items-center gap-3 border-t border-[var(--border)] p-4 md:border-t-0 md:p-5">
          <span className="grid size-9 shrink-0 place-items-center rounded-md bg-amber-500/10 text-amber-600"><Zap size={18} /></span>
          <div className="min-w-0 flex-1">
            <p className="text-xs text-[var(--muted)]">{zh ? '选择性软件加速' : 'Selective offload'}</p>
            <p className="mt-1 truncate text-sm font-semibold">{offloadOn ? (zh ? '直连 IPv4 TCP 加速' : 'Direct IPv4 TCP') : (zh ? '普通转发路径' : 'Standard path')}</p>
            <p className="mt-0.5 truncate text-xs text-[var(--muted)]">{status.offload_reason || (settings.software_offload ? '-' : 'disabled-by-settings')}</p>
          </div>
          <Badge tone={offloadOn ? 'success' : 'neutral'}>{offloadOn ? 'ON' : 'OFF'}</Badge>
        </div>
        <Link className="flex items-center justify-center gap-2 border-t border-[var(--border)] px-5 py-4 text-sm font-medium text-emerald-700 hover:bg-[var(--surface-hover)] dark:text-emerald-400 md:border-t-0" to="/routing-rules">
          {zh ? '透明接管设置' : 'Capture settings'}<ArrowRight size={16} />
        </Link>
      </div>
    </Card>
  )
}
