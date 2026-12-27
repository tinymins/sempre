import {
  AlertTriangle,
  CheckCircle2,
  MinusCircle,
  RefreshCw,
  ShieldAlert,
  XCircle,
} from 'lucide-react'
import { Alert, Card, CodePanel, Tag } from '@acme/components'
import type {
  NetworkDiagnosticFinding,
  NetworkDiagnosticLayer,
  NetworkDiagnosticLayerID,
  NetworkDiagnosticReport,
  NetworkDiagnosticStatus,
} from '../../lib/types'

export type StepPhase = 'pending' | 'running' | 'completed'
export type DiagnosticStep = {
  id: NetworkDiagnosticLayerID
  phase: StepPhase
  result?: NetworkDiagnosticLayer
}

export function DiagnosticTimeline({ steps, zh }: { steps: DiagnosticStep[]; zh: boolean }) {
  return (
    <Card className="!rounded-lg" bodyStyle={{ padding: '1rem 1rem 0' }}>
      <section aria-label={zh ? '分层诊断进度' : 'Layered diagnostic progress'}>
        {steps.map((step, index) => (
          <div key={step.id} className="flex gap-3">
            <div className="flex flex-col items-center">
              <StepIcon step={step} index={index} />
              {index < steps.length - 1 ? (
                <div
                  className={`my-1 w-0.5 flex-1 ${step.phase === 'completed' ? 'bg-emerald-500/40' : 'bg-[var(--border)]'}`}
                />
              ) : null}
            </div>
            <div className="min-w-0 flex-1 pb-5">
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="font-semibold">
                  {index + 1}. {layerName(step.id, zh)}
                </h2>
                <StepStatus step={step} zh={zh} />
              </div>
              <p className="mt-1 text-sm text-[var(--muted)]">
                {step.result
                  ? step.result.summary
                  : step.phase === 'running'
                    ? (zh ? '正在检查这一层…' : 'Checking this layer…')
                    : (zh ? '等待前一层完成' : 'Waiting for the previous layer')}
              </p>
              {step.result?.evidence?.length ? (
                <CodePanel
                  title={zh ? '证据' : 'Evidence'}
                  className="mt-3"
                  maxHeight={220}
                  bodyClassName="font-mono text-xs"
                >
                  <ul className="space-y-1">
                    {step.result.evidence.map((item) => (
                      <li key={item} className="break-all">
                        {item}
                      </li>
                    ))}
                  </ul>
                </CodePanel>
              ) : null}
            </div>
          </div>
        ))}
      </section>
    </Card>
  )
}

function StepIcon({ step, index }: { step: DiagnosticStep; index: number }) {
  if (step.phase === 'pending')
    return (
      <span className="grid size-8 shrink-0 place-items-center rounded-full bg-zinc-500/10 text-sm font-semibold text-[var(--muted)]">
        {index + 1}
      </span>
    )
  if (step.phase === 'running')
    return (
      <span className="grid size-8 shrink-0 place-items-center rounded-full bg-blue-500/10 text-blue-600">
        <RefreshCw className="motion-safe:animate-spin" size={16} />
      </span>
    )
  if (step.result?.status === 'failed')
    return (
      <span className="grid size-8 shrink-0 place-items-center rounded-full bg-red-500/10 text-red-600">
        <XCircle size={18} />
      </span>
    )
  if (step.result?.status === 'warning')
    return (
      <span className="grid size-8 shrink-0 place-items-center rounded-full bg-amber-500/10 text-amber-600">
        <AlertTriangle size={17} />
      </span>
    )
  if (step.result?.status === 'skipped')
    return (
      <span className="grid size-8 shrink-0 place-items-center rounded-full bg-zinc-500/10 text-[var(--muted)]">
        <MinusCircle size={18} />
      </span>
    )
  return (
    <span className="grid size-8 shrink-0 place-items-center rounded-full bg-emerald-500/10 text-emerald-600">
      <CheckCircle2 size={18} />
    </span>
  )
}

function StepStatus({ step, zh }: { step: DiagnosticStep; zh: boolean }) {
  if (step.phase === 'pending') return <Tag color="default">{zh ? '等待' : 'Pending'}</Tag>
  if (step.phase === 'running') return <Tag color="processing">{zh ? '检测中' : 'Running'}</Tag>
  return <StatusTag status={step.result?.status ?? 'skipped'} zh={zh} />
}

export function DiagnosticSummary({ report, zh }: { report: NetworkDiagnosticReport; zh: boolean }) {
  const failed = report.layers.find((layer) => layer.status === 'failed')
  const healthy = report.status === 'passed'
  return (
    <Card className="!rounded-lg" bodyStyle={{ padding: '1rem' }}>
      <div className="flex flex-wrap items-start gap-3">
        <span
          className={`grid size-10 shrink-0 place-items-center rounded-full ${healthy ? 'bg-emerald-500/10 text-emerald-600' : 'bg-red-500/10 text-red-600'}`}
        >
          {healthy ? <CheckCircle2 size={21} /> : <ShieldAlert size={21} />}
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="font-semibold">
              {healthy
                ? (zh ? '分层检查通过' : 'Layered checks passed')
                : (zh ? `问题定位在${layerName(failed?.id, zh)}层` : `Issue located at the ${layerName(failed?.id, zh)} layer`)}
            </h2>
            <StatusTag status={report.status} zh={zh} />
          </div>
          <p className="mt-1 break-all text-xs text-[var(--muted)]">
            {report.target} · {report.host}:{report.port}
          </p>
        </div>
      </div>
    </Card>
  )
}

export function DiagnosticFindings({
  findings,
  zh,
}: {
  findings: NetworkDiagnosticFinding[]
  zh: boolean
}) {
  if (!findings.length)
    return (
      <Alert
        type="success"
        showIcon
        message={zh ? '未发现可定位的网络故障' : 'No actionable network issue was found'}
      />
    )
  return (
    <section className="space-y-3">
      {findings.map((finding) => (
        <Card
          key={finding.code}
          className="!rounded-lg !border-amber-500/40"
          bodyStyle={{ padding: '1rem' }}
        >
          <div className="flex gap-3">
            <AlertTriangle className="mt-0.5 shrink-0 text-amber-600" size={19} />
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="font-semibold">{finding.title}</h3>
                <code className="rounded bg-[var(--surface-hover)] px-1.5 py-0.5 text-[11px]">
                  {finding.code}
                </code>
              </div>
              <p className="mt-2 break-words text-sm">{finding.detail}</p>
            </div>
          </div>
        </Card>
      ))}
    </section>
  )
}

function StatusTag({ status, zh }: { status: NetworkDiagnosticStatus; zh: boolean }) {
  const labels = zh
    ? { passed: '通过', failed: '失败', warning: '警告', skipped: '跳过' }
    : { passed: 'Passed', failed: 'Failed', warning: 'Warning', skipped: 'Skipped' }
  const colors = { passed: 'success', failed: 'error', warning: 'warning', skipped: 'default' } as const
  return <Tag color={colors[status]}>{labels[status]}</Tag>
}

function layerName(id: string | undefined, zh: boolean) {
  const names: Record<string, [string, string]> = {
    runtime: ['运行时', 'runtime'],
    dns: ['DNS', 'DNS'],
    route: ['路由 / TUN', 'route / TUN'],
    tcp: ['TCP', 'TCP'],
    tls: ['TLS', 'TLS'],
    http: ['HTTP', 'HTTP'],
  }
  return names[id ?? '']?.[zh ? 0 : 1] ?? (zh ? '未知' : 'unknown')
}
