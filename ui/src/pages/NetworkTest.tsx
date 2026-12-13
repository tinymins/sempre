import { useMemo } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Activity, CheckCircle2, Clock3, Globe2, RefreshCw, XCircle } from 'lucide-react'
import { Button, Card, Empty, Table, Tag, Tooltip, type TableColumn } from '@acme/components'
import { api } from '../lib/api'
import { useI18n } from '../lib/i18n'
import { useSession } from '../lib/session'
import { compareNumber, compareText } from '../lib/sort'
import type { IpMetadata, NetworkTestReport, NetworkTestResult } from '../lib/types'

interface DnsAnswer {
  address: string
  fake_ip: boolean
}

interface NetworkTestRow extends NetworkTestResult {
  dns_answers?: DnsAnswer[]
  dns_error?: string
}

type NetworkTestReportWithDns = Omit<NetworkTestReport, 'results'> & { results: NetworkTestRow[] }

const defaultResults: NetworkTestRow[] = [
  { id: 'domestic-ip', name: 'Domestic IP', region: 'domestic', category: 'ip', url: 'https://ip.3322.net', ok: false, latency_ms: 0 },
  { id: 'foreign-ip', name: 'Foreign IP', region: 'foreign', category: 'ip', url: 'https://api64.ipify.org?format=json', ok: false, latency_ms: 0 },
  { id: 'baidu', name: 'Baidu', region: 'domestic', category: 'reachability', url: 'https://www.baidu.com/', ok: false, latency_ms: 0 },
  { id: 'google', name: 'Google', region: 'foreign', category: 'reachability', url: 'https://www.google.com/generate_204', ok: false, latency_ms: 0 },
  { id: 'cloudflare', name: '1.1.1.1', region: 'foreign', category: 'reachability', url: 'https://1.1.1.1/', ok: false, latency_ms: 0 },
]

export function NetworkTest() {
  const { t } = useI18n()
  return <div className="space-y-5">
    <div><h1 className="text-xl font-semibold">{t('networkTest')}</h1><p className="mt-1 text-sm text-[var(--muted)]">{t('networkTestDetail')}</p></div>
    <GeneralNetworkTest />
  </div>
}

function GeneralNetworkTest() {
  const { t, locale } = useI18n()
  const { session } = useSession()
  const report = useQuery({
    queryKey: ['network', 'test'],
    queryFn: () => api<NetworkTestReportWithDns>(session!, '/network/test', { method: 'POST' }),
    retry: false,
  })
  const results = report.data?.results.length ? report.data.results : defaultResults
  const okResults = results.filter((item) => item.ok)
  const latencies = okResults.flatMap((item) => item.response_latency_ms === undefined ? [] : [item.response_latency_ms])
  const averageLatency = latencies.length ? Math.round(latencies.reduce((sum, value) => sum + value, 0) / latencies.length) : undefined
  const domesticResult = results.find((item) => item.id === 'domestic-ip')
  const foreignResult = results.find((item) => item.id === 'foreign-ip')
  const domesticIP = domesticResult?.ip || '-'
  const foreignIP = foreignResult?.ip || '-'
  const columns = useMemo<Array<TableColumn<NetworkTestRow>>>(() => [
    {
      title: t('networkTarget'),
      key: 'target',
      minWidth: 240,
      ellipsis: true,
      sorter: (left, right) => compareText(left.name, right.name),
      render: (_value, record) => <Tooltip title={record.url}><div className="flex min-w-0 items-center gap-2"><span className="shrink-0 font-medium">{record.name}</span><Tag className="shrink-0" color={record.region === 'domestic' ? 'green' : 'blue'} bordered={false}>{record.region === 'domestic' ? t('domestic') : t('foreign')}</Tag><span className="truncate text-xs text-[var(--muted)]">{record.url}</span></div></Tooltip>,
    },
    {
      title: t('localDnsResult'),
      key: 'dns',
      width: 240,
      ellipsis: true,
      sorter: (left, right) => compareText(left.dns_answers?.map((answer) => answer.address).join(','), right.dns_answers?.map((answer) => answer.address).join(',')),
      render: (_value, record) => report.isFetching && !report.data ? '-' : <LocalDnsResult result={record} />,
    },
    {
      title: t('status'),
      key: 'status',
      width: 120,
      sorter: (left, right) => Number(left.ok) - Number(right.ok),
      render: (_value, record) => report.isFetching ? <Tag color="processing">{t('loading')}...</Tag> : <Tag color={record.ok ? 'success' : 'error'} icon={record.ok ? <CheckCircle2 /> : <XCircle />}>{record.ok ? t('reachable') : t('unreachable')}</Tag>,
    },
    {
      title: <span title={t('responseLatencyDetail')}>{t('responseLatency')}</span>,
      key: 'latency',
      width: 170,
      align: 'right',
      sorter: (left, right) => compareNumber(left.response_latency_ms, right.response_latency_ms),
      render: (_value, record) => {
        if (!report.data) return '—'
        const firstDuration = record.latency_ms >= 1000 ? `${(record.latency_ms / 1000).toFixed(2)} s` : `${record.latency_ms} ms`
        return <Tooltip title={`${t('firstRequestDuration')} ${firstDuration}`}><span className="whitespace-nowrap tabular-nums"><span className="font-medium">{record.response_latency_ms === undefined ? '—' : `${record.response_latency_ms} ms`}</span><span className="ml-1 text-xs text-[var(--muted)]">/ {firstDuration}</span></span></Tooltip>
      },
    },
    {
      title: 'HTTP',
      dataIndex: 'http_status',
      width: 90,
      align: 'right',
      sorter: (left, right) => compareNumber(left.http_status, right.http_status),
      render: (value) => report.isFetching && !report.data ? '-' : value || '-',
    },
    {
      title: t('ipAddress'),
      dataIndex: 'ip',
      width: 280,
      ellipsis: true,
      sorter: (left, right) => compareText(left.ip, right.ip),
      render: (_value, record) => report.isFetching && !report.data ? '-' : <IpAddress result={record} />,
    },
    {
      title: t('details'),
      dataIndex: 'detail',
      minWidth: 220,
      ellipsis: true,
      sorter: (left, right) => compareText(left.detail, right.detail),
      render: (value) => {
        const message = report.isError ? (report.error instanceof Error ? report.error.message : t('operationFailed')) : value ? String(value) : ''
        return message ? <Tooltip title={message}><span className="block truncate text-red-600 dark:text-red-400">{message}</span></Tooltip> : <span className="text-[var(--muted)]">-</span>
      },
    },
  ], [report.data, report.error, report.isError, report.isFetching, t])

  return <div className="mt-5 space-y-5">
    <div className="flex min-h-8 justify-end">
      <Button variant="primary" icon={<RefreshCw size={16} />} disabled={report.isFetching} onClick={() => report.refetch()}>{locale === 'zh-CN' ? '重新检测' : 'Run again'}</Button>
    </div>
    <div className="grid gap-3 md:grid-cols-2 xl:grid-cols-4">
      <Metric icon={CheckCircle2} label={t('reachable')} value={`${okResults.length}/${results.length}`} tone="green" />
      <Metric icon={Clock3} label={t('averageResponseLatency')} value={averageLatency === undefined ? '—' : `${averageLatency} ms`} tone="cyan" />
      <Metric icon={Activity} label={t('domesticIP')} value={domesticIP} detail={formatIpMetadata(domesticResult?.ip_metadata)} tone="cyan" />
      <Metric icon={Globe2} label={t('foreignIP')} value={foreignIP} detail={formatIpMetadata(foreignResult?.ip_metadata)} tone="blue" />
    </div>
    <Card className="!rounded-lg" bodyStyle={{ padding: 0 }}>
      <Table<NetworkTestRow>
        rowKey="id"
        size="middle"
        pagination={false}
        columns={columns}
        dataSource={results}
        scroll={{ x: 1220 }}
        locale={{ emptyText: report.isError ? (report.error instanceof Error ? report.error.message : t('operationFailed')) : <Empty description={t('noData')} /> }}
      />
    </Card>
  </div>
}

function LocalDnsResult({ result }: { result: NetworkTestRow }) {
  if (!result.dns_answers?.length) {
    return result.dns_error ? <Tooltip title={result.dns_error}><span className="block truncate text-red-600 dark:text-red-400">{result.dns_error}</span></Tooltip> : '-'
  }
  const primary = result.dns_answers[0]
  const extra = result.dns_answers.length - 1
  const summary = result.dns_answers.map((answer) => `${answer.address} (${answer.fake_ip ? 'Fake-IP' : 'Real-IP'})`).join(', ')
  return <Tooltip title={summary}><div className="flex min-w-0 items-center gap-1.5"><span className="min-w-0 truncate font-medium tabular-nums">{primary.address}</span><Tag className="shrink-0" size="small" color={primary.fake_ip ? 'warning' : 'success'} bordered={false}>{primary.fake_ip ? 'Fake-IP' : 'Real-IP'}</Tag>{extra > 0 ? <span className="shrink-0 text-xs text-[var(--muted)]">+{extra}</span> : null}</div></Tooltip>
}

function IpAddress({ result }: { result: NetworkTestResult }) {
  if (!result.ip) return '-'
  const metadata = formatIpMetadata(result.ip_metadata)
  return <Tooltip title={metadata ? `${result.ip} · ${metadata}` : result.ip}><div className="flex min-w-0 items-center gap-2"><span className="shrink-0 font-medium tabular-nums">{result.ip}</span>{metadata ? <span className="truncate text-xs text-[var(--muted)]">{metadata}</span> : null}</div></Tooltip>
}

function formatIpMetadata(metadata?: IpMetadata) {
  if (!metadata) return ''
  const location = unique([metadata.country, metadata.region, metadata.city]).join(' · ')
  const networkName = metadata.isp || metadata.organization || metadata.asn_organization
  return unique([location, networkName, metadata.asn ? `AS${metadata.asn}` : undefined]).join(' · ')
}

function unique(values: Array<string | undefined>) {
  return [...new Set(values.filter((value): value is string => Boolean(value)))]
}

function Metric({ icon: Icon, label, value, detail, tone }: { icon: typeof Activity; label: string; value: string; detail?: string; tone: 'green' | 'cyan' | 'blue' }) {
  const colors = {
    green: 'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400',
    cyan: 'bg-cyan-500/10 text-cyan-700 dark:text-cyan-400',
    blue: 'bg-blue-500/10 text-blue-700 dark:text-blue-400',
  }
  return <Card className="!rounded-lg" bodyStyle={{ padding: '1rem' }}><span className={`grid size-8 place-items-center rounded-md ${colors[tone]}`}><Icon size={17} /></span><p className="mt-5 truncate text-xs text-[var(--muted)]">{label}</p><p className="mt-1 truncate text-lg font-semibold tabular-nums" title={value}>{value}</p>{detail ? <p className="mt-1 truncate text-xs text-[var(--muted)]" title={detail}>{detail}</p> : null}</Card>
}
