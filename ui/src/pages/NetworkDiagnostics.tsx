import { useEffect, useRef, useState, type FormEvent } from 'react'
import {
  AlertTriangle,
  Cable,
  CheckCircle2,
  ChevronDown,
  DatabaseZap,
  GitBranch,
  MinusCircle,
  Play,
  Radar,
  RefreshCw,
  ShieldAlert,
  Square,
  XCircle,
} from 'lucide-react'
import {
  Alert,
  AutoComplete,
  Button,
  Card,
  Checkbox,
  CodePanel,
  Input,
  PillTabBar,
  Select,
  Tag,
} from '@acme/components'
import { streamRequest } from '../lib/api'
import type { DiagnosticsTabMode } from '../lib/dnsTraceTypes'
import { useI18n } from '../lib/i18n'
import { useOpenwrt } from '../lib/platform'
import { useSession } from '../lib/session'
import type {
  NetworkDiagnosticFinding,
  NetworkDiagnosticLayer,
  NetworkDiagnosticLayerID,
  NetworkDiagnosticReport,
  NetworkDiagnosticStatus,
} from '../lib/types'
import { DnsComparisonTable, DnsFindingsPanel } from './networkDiagnostics/dns/DnsFindingsAndCompare'
import { DnsLiveCaptureView } from './networkDiagnostics/dns/DnsLiveCaptureView'
import { DnsRulePreviewPanel } from './networkDiagnostics/dns/DnsRulePreviewPanel'
import { DnsTraceTree, ProvenanceLegend } from './networkDiagnostics/dns/DnsTraceTree'
import { useDnsEntryOptions, useStandaloneDnsTrace } from './networkDiagnostics/dns/useDnsTrace'
import { RulePreview } from './networkDiagnostics/RulePreview'
import { TracePanel } from './networkDiagnostics/TracePanel'
import { useNetworkTrace } from './networkDiagnostics/useNetworkTrace'

const DEFAULT_FULL_TARGET = 'https://www.google.com/generate_204'
const DEFAULT_DNS_TARGET = 'www.google.com'
const FULL_TARGETS = [
  DEFAULT_FULL_TARGET,
  'https://www.baidu.com/',
  'https://1.1.1.1/',
  'https://ip.3322.net',
  'https://api64.ipify.org?format=json',
]
const DNS_TARGETS = [
  'www.google.com',
  'www.baidu.com',
  'github.com',
  'nas.lan',
  'doubleclick.net',
]
const LAYER_IDS: NetworkDiagnosticLayerID[] = ['runtime', 'dns', 'route', 'tcp', 'tls', 'http']
const QUERY_PRESETS = ['A', 'AAAA', 'HTTPS', 'ALL'] as const

type StepPhase = 'pending' | 'running' | 'completed'
type DiagnosticStep = { id: NetworkDiagnosticLayerID; phase: StepPhase; result?: NetworkDiagnosticLayer }
const initialSteps = (): DiagnosticStep[] => LAYER_IDS.map((id) => ({ id, phase: 'pending' }))

export function NetworkDiagnostics() {
  const { locale } = useI18n()
  const { session } = useSession()
  const openwrt = useOpenwrt() === true
  const zh = locale === 'zh-CN'

  const [tab, setTab] = useState<DiagnosticsTabMode>('full')
  const [draft, setDraft] = useState(DEFAULT_FULL_TARGET)
  const [queryPreset, setQueryPreset] = useState<(typeof QUERY_PRESETS)[number]>('A')
  const [dnsEntry, setDnsEntry] = useState<string>('')
  const [customDns, setCustomDns] = useState<string>('223.5.5.5:53')
  const [compareEntries, setCompareEntries] = useState<boolean>(false)

  const entryQuery = useDnsEntryOptions(session)
  const entries = entryQuery.data?.entries ?? []
  const effectiveEntry = dnsEntry || entries.find((e) => e.recommended)?.id || entries[0]?.id || ''
  const queryTypes = queryPreset === 'ALL' ? ['A', 'AAAA', 'HTTPS'] : [queryPreset]

  const trace = useNetworkTrace(session, zh)
  const dnsTrace = useStandaloneDnsTrace(session, zh)

  const [previewExpanded, setPreviewExpanded] = useState(true)
  const [auxiliaryExpanded, setAuxiliaryExpanded] = useState(false)
  const [auxiliaryTarget, setAuxiliaryTarget] = useState<string | null>(null)
  const [steps, setSteps] = useState(initialSteps)
  const [report, setReport] = useState<NetworkDiagnosticReport | null>(null)
  const [running, setRunning] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const controllerRef = useRef<AbortController | null>(null)

  useEffect(() => () => controllerRef.current?.abort(), [])

  const handleTabChange = (next: DiagnosticsTabMode) => {
    setTab(next)
    if (next === 'dns' && draft === DEFAULT_FULL_TARGET) {
      setDraft(DEFAULT_DNS_TARGET)
    } else if ((next === 'full' || next === 'proxy') && draft === DEFAULT_DNS_TARGET) {
      setDraft(DEFAULT_FULL_TARGET)
    }
  }

  const startDiagnostics = (target: string) => {
    controllerRef.current?.abort()
    const controller = new AbortController()
    controllerRef.current = controller
    setSteps(initialSteps())
    setReport(null)
    setError(null)
    setRunning(true)
    setAuxiliaryTarget(target)
    let terminalReceived = false

    void (async () => {
      try {
        await streamRequest(session!, '/network/diagnostics', { target }, (event, data) => {
          if (controller.signal.aborted) return
          if (event === 'layer-started') {
            const { layer } = data as { layer: NetworkDiagnosticLayerID }
            setSteps((cur) => cur.map((s) => (s.id === layer ? { ...s, phase: 'running' } : s)))
          } else if (event === 'layer-completed') {
            const { layer } = data as { layer: NetworkDiagnosticLayer }
            setSteps((cur) => cur.map((s) => (s.id === layer.id ? { id: layer.id, phase: 'completed', result: layer } : s)))
          } else if (event === 'result') {
            terminalReceived = true
            setReport(data as NetworkDiagnosticReport)
            setRunning(false)
          } else if (event === 'error') {
            terminalReceived = true
            setError((data as { message?: string }).message ?? (zh ? '诊断流返回错误' : 'Diagnostic stream error'))
            setRunning(false)
          }
        }, controller.signal)
        if (!terminalReceived && !controller.signal.aborted) {
          setError(zh ? '诊断流在返回最终结果前结束' : 'Diagnostic stream ended early')
          setRunning(false)
        }
      } catch (streamError) {
        if (!controller.signal.aborted) {
          setError(streamError instanceof Error ? streamError.message : String(streamError))
          setRunning(false)
        }
      }
    })()
  }

  const activeBusy = Boolean(running || trace.run?.running || dnsTrace.run?.running)

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const target = draft.trim()
    if (!target || activeBusy) return
    setPreviewExpanded(false)
    if (tab === 'dns') {
      dnsTrace.start({
        target,
        entry: effectiveEntry,
        customDns,
        queryTypes,
        compareEntries,
      })
    } else if (tab === 'proxy') {
      trace.start(target)
    } else {
      const normalized = target.includes('://') ? target : `https://${target}/`
      setDraft(normalized)
      trace.start(normalized, {
        dnsEntry: effectiveEntry,
        queryTypes,
        customDns,
      })
    }
  }

  const tabs = [
    { key: 'full' as const, label: zh ? '完整链路' : 'Full Chain', icon: GitBranch },
    { key: 'dns' as const, label: zh ? 'DNS 链路' : 'DNS Chain', icon: DatabaseZap },
    { key: 'proxy' as const, label: zh ? '代理链路' : 'Proxy Chain', icon: Cable },
    ...(openwrt ? [{ key: 'live' as const, label: zh ? '实时追踪' : 'Live Client', icon: Radar }] : []),
  ]

  const suggestions = tab === 'dns' ? DNS_TARGETS : FULL_TARGETS

  return (
    <div className="space-y-5">
      <div className="rounded-[18px] border border-[var(--border)] bg-[var(--surface)] shadow-[0_10px_35px_#183a2310]">
        <header className="border-b border-[var(--border)] px-4 py-[22px] sm:px-[26px]">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2 text-sm font-medium">
              <span className="grid size-6 place-items-center rounded-[7px] bg-emerald-700 text-white dark:bg-emerald-300 dark:text-emerald-950">S</span>
              <span>Sempre <span className="mx-2 text-[var(--muted)]">/</span> {zh ? '网络诊断' : 'Network diagnostics'}</span>
            </div>
            <PillTabBar sticky={false} tabs={tabs} activeTab={tab} onTabChange={handleTabChange} />
          </div>
          <h1 className="mt-[18px] text-[23px] font-medium tracking-tight">
            {tab === 'live'
              ? (zh ? '实时局域网 DNS 追踪' : 'Live LAN Client DNS Trace')
              : tab === 'dns'
                ? (zh ? 'DNS 全链路解析追踪' : 'DNS Resolution Chain Trace')
                : (zh ? '完整网络请求链路追踪' : 'Full Request Chain Trace')}
          </h1>
          <p className="mt-2 text-xs text-[var(--muted)]">
            {zh
              ? '从透明接管、前置 AdGuard Home、sing-box 规则与上游试探，直到代理出站 · 每一步明确标注证据来源'
              : 'Trace DNS interception, AdGuard Home, sing-box rules, upstream probes, and proxy egress with explicit evidence provenance'}
          </p>
        </header>

        <div className="px-4 pb-6 pt-[22px] sm:px-[26px]">
          {tab === 'live' ? (
            <DnsLiveCaptureView session={session} zh={zh} />
          ) : (
            <>
              <form className="space-y-3" onSubmit={submit}>
                <div className="flex flex-col gap-2.5 sm:flex-row sm:items-end">
                  <label className="min-w-0 flex-1">
                    <span className="mb-2 block text-sm">
                      {tab === 'dns' ? (zh ? '目标域名' : 'Target domain') : (zh ? '目标地址' : 'Target address')}
                    </span>
                    <AutoComplete
                      className="w-full"
                      value={draft}
                      options={suggestions}
                      filterOption={(input, option) =>
                        suggestions.includes(input) || option.value.toLowerCase().includes(input.toLowerCase())
                      }
                      placeholder={tab === 'dns' ? DEFAULT_DNS_TARGET : DEFAULT_FULL_TARGET}
                      disabled={activeBusy}
                      onChange={(value) => {
                        setDraft(value)
                        setPreviewExpanded(true)
                      }}
                    />
                  </label>
                  {trace.run?.running || dnsTrace.run?.running ? (
                    <Button
                      htmlType="button"
                      className="!h-9 !rounded-[9px] !bg-emerald-700 !px-4 dark:!bg-emerald-300 dark:!text-emerald-950"
                      variant="primary"
                      icon={<Square size={14} />}
                      onClick={(e) => {
                        e.preventDefault()
                        trace.stop()
                        dnsTrace.stop()
                      }}
                    >
                      {zh ? '停止测试' : 'Stop test'}
                    </Button>
                  ) : (
                    <Button
                      className="!h-9 !rounded-[9px] !bg-emerald-700 !px-4 dark:!bg-emerald-300 dark:!text-emerald-950"
                      htmlType="submit"
                      variant="primary"
                      disabled={!draft.trim() || running}
                      icon={trace.run || dnsTrace.run ? <RefreshCw size={14} /> : <Play size={14} />}
                    >
                      {zh ? '开始调试' : 'Run trace'}
                    </Button>
                  )}
                </div>

                {tab !== 'proxy' ? (
                  <div className="flex flex-wrap items-center gap-3 pt-1">
                    <div className="flex items-center gap-1.5">
                      <span className="text-xs text-[var(--muted)]">{zh ? '查询类型' : 'Record'}:</span>
                      <div className="inline-flex rounded-lg border border-[var(--border)] bg-[var(--surface-hover)] p-0.5">
                        {QUERY_PRESETS.map((preset) => (
                          <Button
                            key={preset}
                            size="small"
                            variant={queryPreset === preset ? 'primary' : 'unstyled'}
                            className="!h-7 !px-2.5 text-xs"
                            disabled={activeBusy}
                            onClick={() => setQueryPreset(preset)}
                          >
                            {preset === 'ALL' ? (zh ? '全部' : 'All') : preset}
                          </Button>
                        ))}
                      </div>
                    </div>

                    {entries.length > 0 ? (
                      <div className="flex items-center gap-1.5">
                        <span className="text-xs text-[var(--muted)]">{zh ? '解析入口' : 'Entry'}:</span>
                        <Select
                          size="small"
                          className="min-w-[195px]"
                          value={effectiveEntry}
                          disabled={activeBusy}
                          options={entries.map((e) => ({ value: e.id, label: e.label }))}
                          onChange={(val) => setDnsEntry(String(val ?? ''))}
                        />
                      </div>
                    ) : null}

                    {effectiveEntry === 'custom' ? (
                      <Input
                        className="w-44 !h-7 text-xs"
                        value={customDns}
                        disabled={activeBusy}
                        placeholder="223.5.5.5:53 / tls://..."
                        onChange={(e) => setCustomDns(e.target.value)}
                      />
                    ) : null}

                    {tab === 'dns' && entries.length > 2 ? (
                      <Checkbox
                        checked={compareEntries}
                        disabled={activeBusy}
                        onChange={(e) => setCompareEntries(e.target.checked)}
                      >
                        <span className="text-xs">{zh ? '同时执行多入口对比' : 'Compare all entrypoints'}</span>
                      </Checkbox>
                    ) : null}
                  </div>
                ) : null}
              </form>

              {tab === 'proxy' ? (
                <RulePreview
                  target={draft}
                  session={session}
                  zh={zh}
                  expanded={previewExpanded}
                  onToggle={() => setPreviewExpanded((v) => !v)}
                />
              ) : (
                <DnsRulePreviewPanel
                  target={draft}
                  queryTypes={queryTypes}
                  entry={effectiveEntry}
                  customDns={customDns}
                  session={session}
                  zh={zh}
                  expanded={previewExpanded}
                  onToggle={() => setPreviewExpanded((v) => !v)}
                />
              )}

              <section className="mt-6 space-y-5 border-t border-[var(--border)] pt-5" aria-label={zh ? '调试结果' : 'Trace results'}>
                {tab !== 'proxy' ? <ProvenanceLegend zh={zh} /> : null}

                {tab === 'dns' ? (
                  <div className="space-y-5">
                    {dnsTrace.run?.error ? <Alert type="error" showIcon message={dnsTrace.run.error} /> : null}
                    <DnsFindingsPanel findings={dnsTrace.run?.report?.findings} zh={zh} />
                    <DnsComparisonTable rows={dnsTrace.run?.report?.comparisons} zh={zh} />
                    {dnsTrace.run?.queries.length ? (
                      <DnsTraceTree queries={dnsTrace.run.queries} zh={zh} />
                    ) : (
                      <div className="flex min-h-[130px] flex-col items-center justify-center gap-1.5 text-center text-sm text-[var(--muted)]">
                        <DatabaseZap size={24} />
                        <span>
                          {dnsTrace.run?.running
                            ? (zh ? '正在追踪各层 DNS 解析与日志证据…' : 'Collecting DNS resolution and log evidence…')
                            : (zh ? '点击「开始调试」查看完整 DNS 解析分支树' : 'Click Run trace to inspect the DNS resolution tree')}
                        </span>
                      </div>
                    )}
                  </div>
                ) : (
                  <>
                    {tab === 'full' && trace.run?.dnsReport ? (
                      <div className="space-y-4 rounded-xl border border-[var(--border)] bg-[var(--surface-hover)]/30 p-4">
                        <div>
                          <h2 className="text-base font-medium">
                            {zh ? '上半段 · DNS 解析链路（为什么得到这个 IP）' : 'Part 1 · DNS Resolution Chain'}
                          </h2>
                          <p className="mt-0.5 text-xs text-[var(--muted)]">
                            {zh
                              ? `解析域名 ${trace.run.dnsReport.domain} · 下方代理连接直接使用本次解析返回的首个地址`
                              : `Resolved ${trace.run.dnsReport.domain} · the proxy trace below connects directly to the returned address`}
                          </p>
                        </div>
                        <DnsFindingsPanel findings={trace.run.dnsReport.findings} zh={zh} />
                        <DnsTraceTree queries={trace.run.dnsReport.queries} zh={zh} />
                      </div>
                    ) : null}

                    <div>
                      {tab === 'full' && trace.run?.dnsReport ? (
                        <h2 className="mb-3 text-base font-medium">
                          {zh ? '下半段 · 业务代理链路（这个 IP 为什么走这个出口）' : 'Part 2 · Proxy & Transport Chain'}
                        </h2>
                      ) : null}
                      <TracePanel key={trace.run?.generation ?? 0} run={trace.run} zh={zh} />
                    </div>
                  </>
                )}

                {!openwrt && tab !== 'dns' ? (
                  <section className="space-y-3 border-t border-[var(--border)] pt-4" aria-label={zh ? '补充检查' : 'Supplementary checks'}>
                    <div className="flex flex-wrap items-center justify-between gap-3">
                      <Button
                        variant="unstyled"
                        className="min-w-0 !justify-start gap-2 py-2 text-left text-sm"
                        aria-expanded={auxiliaryExpanded}
                        onClick={() => setAuxiliaryExpanded(!auxiliaryExpanded)}
                      >
                        <ChevronDown size={15} className={`shrink-0 ${auxiliaryExpanded ? 'rotate-180' : ''}`} />
                        <span>{zh ? '补充检查' : 'Supplementary checks'}</span>
                        <Tag color="default">{zh ? '系统检查 · 独立探测' : 'System checks · independent probes'}</Tag>
                      </Button>
                      <Button
                        disabled={!draft.trim() || activeBusy}
                        onClick={() => {
                          setAuxiliaryExpanded(true)
                          startDiagnostics(draft.trim())
                        }}
                      >
                        {zh ? (running ? '检查中…' : '运行分层检查') : (running ? 'Checking…' : 'Run layered checks')}
                      </Button>
                    </div>
                    {error ? <Alert type="error" showIcon message={zh ? '诊断运行失败' : 'Diagnostics failed'} description={error} /> : null}
                    {auxiliaryExpanded ? (
                      <>
                        {auxiliaryTarget ? <DiagnosticTimeline steps={steps} zh={zh} /> : null}
                        {report ? <><DiagnosticSummary report={report} zh={zh} /><Findings findings={report.findings} zh={zh} /></> : null}
                      </>
                    ) : null}
                  </section>
                ) : null}
              </section>
            </>
          )}
        </div>

        <footer className="flex flex-wrap justify-between gap-2 border-t border-[var(--border)] px-4 py-3 text-[11px] text-[var(--muted)] sm:px-[26px]">
          <span>{zh ? '实测仅使用本次运行证据' : 'Measured records come from this run only'}</span>
          <span>{zh ? '未观测的链路保持未知，绝不伪造结论' : 'Unobserved paths remain explicitly marked'}</span>
        </footer>
      </div>
    </div>
  )
}

function DiagnosticTimeline({ steps, zh }: { steps: DiagnosticStep[]; zh: boolean }) {
  return <Card className="!rounded-lg" bodyStyle={{ padding: '1rem 1rem 0' }}><section aria-label={zh ? '分层诊断进度' : 'Layered diagnostic progress'}>{steps.map((step, index) => <div key={step.id} className="flex gap-3"><div className="flex flex-col items-center"><StepIcon step={step} index={index} />{index < steps.length - 1 ? <div className={`my-1 w-0.5 flex-1 ${step.phase === 'completed' ? 'bg-emerald-500/40' : 'bg-[var(--border)]'}`} /> : null}</div><div className="min-w-0 flex-1 pb-5"><div className="flex flex-wrap items-center gap-2"><h2 className="font-semibold">{index + 1}. {layerName(step.id, zh)}</h2><StepStatus step={step} zh={zh} /></div><p className="mt-1 text-sm text-[var(--muted)]">{step.result ? step.result.summary : step.phase === 'running' ? (zh ? '正在检查这一层…' : 'Checking this layer…') : (zh ? '等待前一层完成' : 'Waiting for the previous layer')}</p>{step.result?.evidence?.length ? <CodePanel title={zh ? '证据' : 'Evidence'} className="mt-3" maxHeight={220} bodyClassName="font-mono text-xs"><ul className="space-y-1">{step.result.evidence.map((item) => <li key={item} className="break-all">{item}</li>)}</ul></CodePanel> : null}</div></div>)}</section></Card>
}

function StepIcon({ step, index }: { step: DiagnosticStep; index: number }) {
  if (step.phase === 'pending') return <span className="grid size-8 shrink-0 place-items-center rounded-full bg-zinc-500/10 text-sm font-semibold text-[var(--muted)]">{index + 1}</span>
  if (step.phase === 'running') return <span className="grid size-8 shrink-0 place-items-center rounded-full bg-blue-500/10 text-blue-600"><RefreshCw className="motion-safe:animate-spin" size={16} /></span>
  if (step.result?.status === 'failed') return <span className="grid size-8 shrink-0 place-items-center rounded-full bg-red-500/10 text-red-600"><XCircle size={18} /></span>
  if (step.result?.status === 'warning') return <span className="grid size-8 shrink-0 place-items-center rounded-full bg-amber-500/10 text-amber-600"><AlertTriangle size={17} /></span>
  if (step.result?.status === 'skipped') return <span className="grid size-8 shrink-0 place-items-center rounded-full bg-zinc-500/10 text-[var(--muted)]"><MinusCircle size={18} /></span>
  return <span className="grid size-8 shrink-0 place-items-center rounded-full bg-emerald-500/10 text-emerald-600"><CheckCircle2 size={18} /></span>
}

function StepStatus({ step, zh }: { step: DiagnosticStep; zh: boolean }) {
  if (step.phase === 'pending') return <Tag color="default">{zh ? '等待' : 'Pending'}</Tag>
  if (step.phase === 'running') return <Tag color="processing">{zh ? '检测中' : 'Running'}</Tag>
  return <StatusTag status={step.result?.status ?? 'skipped'} zh={zh} />
}

function DiagnosticSummary({ report, zh }: { report: NetworkDiagnosticReport; zh: boolean }) {
  const failed = report.layers.find((layer) => layer.status === 'failed')
  const healthy = report.status === 'passed'
  return <Card className="!rounded-lg" bodyStyle={{ padding: '1rem' }}><div className="flex flex-wrap items-start gap-3"><span className={`grid size-10 shrink-0 place-items-center rounded-full ${healthy ? 'bg-emerald-500/10 text-emerald-600' : 'bg-red-500/10 text-red-600'}`}>{healthy ? <CheckCircle2 size={21} /> : <ShieldAlert size={21} />}</span><div className="min-w-0 flex-1"><div className="flex flex-wrap items-center gap-2"><h2 className="font-semibold">{healthy ? (zh ? '分层检查通过' : 'Layered checks passed') : (zh ? `问题定位在${layerName(failed?.id, zh)}层` : `Issue located at the ${layerName(failed?.id, zh)} layer`)}</h2><StatusTag status={report.status} zh={zh} /></div><p className="mt-1 break-all text-xs text-[var(--muted)]">{report.target} · {report.host}:{report.port}</p></div></div></Card>
}

function Findings({ findings, zh }: { findings: NetworkDiagnosticFinding[]; zh: boolean }) {
  if (!findings.length) return <Alert type="success" showIcon message={zh ? '未发现可定位的网络故障' : 'No actionable network issue was found'} />
  return <section className="space-y-3">{findings.map((finding) => <Card key={finding.code} className="!rounded-lg !border-amber-500/40" bodyStyle={{ padding: '1rem' }}><div className="flex gap-3"><AlertTriangle className="mt-0.5 shrink-0 text-amber-600" size={19} /><div className="min-w-0"><div className="flex flex-wrap items-center gap-2"><h3 className="font-semibold">{finding.title}</h3><code className="rounded bg-[var(--surface-hover)] px-1.5 py-0.5 text-[11px]">{finding.code}</code></div><p className="mt-2 break-words text-sm">{finding.detail}</p></div></div></Card>)}</section>
}

function StatusTag({ status, zh }: { status: NetworkDiagnosticStatus; zh: boolean }) {
  const labels = zh ? { passed: '通过', failed: '失败', warning: '警告', skipped: '跳过' } : { passed: 'Passed', failed: 'Failed', warning: 'Warning', skipped: 'Skipped' }
  const colors = { passed: 'success', failed: 'error', warning: 'warning', skipped: 'default' } as const
  return <Tag color={colors[status]}>{labels[status]}</Tag>
}

function layerName(id: string | undefined, zh: boolean) {
  const names: Record<string, [string, string]> = { runtime: ['运行时', 'runtime'], dns: ['DNS', 'DNS'], route: ['路由 / TUN', 'route / TUN'], tcp: ['TCP', 'TCP'], tls: ['TLS', 'TLS'], http: ['HTTP', 'HTTP'] }
  return names[id ?? '']?.[zh ? 0 : 1] ?? (zh ? '未知' : 'unknown')
}
