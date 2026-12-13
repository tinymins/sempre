import { useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Checkbox, Select, Table, Tooltip, type TableColumn } from '@acme/components'
import { Ban, Search, X } from 'lucide-react'
import { api } from '../lib/api'
import { formatBytes, formatDate } from '../lib/format'
import { directLabel } from '../lib/directLabel'
import { useI18n } from '../lib/i18n'
import { useSession } from '../lib/session'
import { compareNumber, compareText } from '../lib/sort'
import { useConnectionRows, type ConnectionRowData } from '../lib/useConnectionRows'
import type { Connection, ConnectionSnapshot } from '../lib/types'
import { Badge, Button, EmptyState, Input, PageTitle, Spinner } from '../components/ui'

export function Connections() {
  const { t, locale } = useI18n()
  const { session } = useSession()
  const queryClient = useQueryClient()
  const [search, setSearch] = useState('')
  const [keepClosed, setKeepClosed] = useState(false)
  const [sources, setSources] = useState<string[]>([])
  const [processes, setProcesses] = useState<string[]>([])
  const connections = useQuery({ queryKey: ['runtime', 'connections'], queryFn: () => api<ConnectionSnapshot>(session!, '/runtime/connections'), refetchInterval: 2000, retry: false })
  const close = useMutation({
    mutationFn: (id: string) => api(session!, '/runtime/connections/close', { method: 'POST', body: JSON.stringify({ id }) }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['runtime', 'connections'] }),
  })
  const connectionItems = useConnectionRows(connections.data, connections.dataUpdatedAt, keepClosed)
  const sourceOptions = useMemo(() => connectionFilterOptions(connectionItems.map((item) => item.metadata.source_ip || ''), sources), [connectionItems, sources])
  const processOptions = useMemo(() => connectionFilterOptions(connectionItems.map((item) => item.metadata.process || ''), processes), [connectionItems, processes])
  const rows = useMemo(() => {
    const query = search.toLowerCase()
    return connectionItems
      .filter((item) => connectionText(item).includes(query)
        && (!sources.length || sources.includes(item.metadata.source_ip || ''))
        && (!processes.length || processes.includes(item.metadata.process || '')))
      .sort((left, right) => connectionStart(right) - connectionStart(left))
  }, [connectionItems, search, sources, processes])

  const columns: Array<TableColumn<ConnectionRowData>> = [
    {
      title: t('host'),
      key: 'host',
      minWidth: 240,
      ellipsis: true,
      sorter: (left, right) => compareText(connectionTarget(left), connectionTarget(right)) || compareNumber(left.metadata.destination_port, right.metadata.destination_port),
      render: (_value, item) => {
        const target = connectionTarget(item)
        const endpoint = item.metadata.destination_port ? `${target}:${item.metadata.destination_port}` : target
        const network = item.metadata.network
        return <Tooltip title={`${endpoint}${network ? ` (${network})` : ''}`}><div className="flex min-w-0 items-center gap-1.5"><span className="truncate font-medium">{endpoint}</span>{network ? <span className="shrink-0 text-xs uppercase text-[var(--muted)]">{network}</span> : null}</div></Tooltip>
      },
    },
    {
      title: t('source'),
      key: 'source',
      width: 175,
      ellipsis: true,
      sorter: (left, right) => compareText(left.metadata.source_ip || '', right.metadata.source_ip || '') || compareNumber(left.metadata.source_port, right.metadata.source_port),
      render: (_value, item) => {
        const source = item.metadata.source_port ? `${item.metadata.source_ip || '-'}:${item.metadata.source_port}` : (item.metadata.source_ip || '-')
        return <Tooltip title={item.metadata.inbound_user ? `${source} (${item.metadata.inbound_user})` : source}><div className="flex min-w-0 items-center gap-1.5"><span className="truncate font-mono text-xs">{source}</span>{item.metadata.inbound_user ? <span className="shrink-0 text-xs text-[var(--muted)]">{item.metadata.inbound_user}</span> : null}</div></Tooltip>
      },
    },
    {
      title: t('process'),
      key: 'process',
      width: 220,
      ellipsis: true,
      sorter: (left, right) => compareText(left.metadata.process || '', right.metadata.process || '') || compareText(left.rule || '', right.rule || ''),
      render: (_value, item) => {
        const detail = [item.metadata.process_path || item.metadata.process, item.rule].filter(Boolean).join(' · ')
        return <Tooltip title={detail || undefined}><div className="flex min-w-0 items-center gap-1.5"><span className="shrink-0">{item.metadata.process || '-'}</span>{item.rule ? <span className="truncate text-xs text-[var(--muted)]">· {item.rule}</span> : null}</div></Tooltip>
      },
    },
    {
      title: t('chain'),
      key: 'chain',
      width: 220,
      ellipsis: true,
      sorter: (left, right) => compareText((left.chains || []).join(' '), (right.chains || []).join(' ')),
      render: (_value, item) => {
        const chainText = item.chains?.map(directLabel).join(' → ')
        return <Tooltip title={chainText || undefined}><div className="flex min-w-0 items-center gap-1 overflow-hidden">{item.chains?.length ? item.chains.map((chain) => <Badge key={chain} tone="info">{directLabel(chain)}</Badge>) : '-'}</div></Tooltip>
      },
    },
    { title: t('download'), dataIndex: 'download', width: 105, align: 'right', className: 'whitespace-nowrap tabular-nums', sorter: (left, right) => left.download - right.download, render: (value) => formatBytes(value) },
    { title: t('upload'), dataIndex: 'upload', width: 105, align: 'right', className: 'whitespace-nowrap tabular-nums', sorter: (left, right) => left.upload - right.upload, render: (value) => formatBytes(value) },
    {
      title: locale === 'zh-CN' ? '下载速度' : 'Download speed',
      key: 'downloadSpeed',
      width: 120,
      align: 'right',
      className: 'whitespace-nowrap tabular-nums',
      sorter: (left, right) => (left.downloadSpeed ?? -1) - (right.downloadSpeed ?? -1),
      render: (_value, item) => item.closed ? <Badge>{locale === 'zh-CN' ? '已关闭' : 'Closed'}</Badge> : item.downloadSpeed === null ? '—' : formatBytes(item.downloadSpeed, '/s'),
    },
    {
      title: locale === 'zh-CN' ? '上传速度' : 'Upload speed',
      key: 'uploadSpeed',
      width: 120,
      align: 'right',
      className: 'whitespace-nowrap tabular-nums',
      sorter: (left, right) => (left.uploadSpeed ?? -1) - (right.uploadSpeed ?? -1),
      render: (_value, item) => item.closed || item.uploadSpeed === null ? '—' : formatBytes(item.uploadSpeed, '/s'),
    },
    { title: t('uptime'), key: 'start', width: 165, className: 'whitespace-nowrap tabular-nums', sorter: (left, right) => connectionStart(left) - connectionStart(right), render: (_value, item) => formatDate(item.start) },
    { title: '', key: 'actions', width: 56, align: 'right', render: (_value, item) => <Button size="small" variant="ghost" title={t('close')} aria-label={t('close')} disabled={close.isPending || item.closed} onClick={() => close.mutate(item.id)}>{close.isPending && !item.closed ? <Spinner /> : <X size={14} />}</Button> },
  ]

  return <div className="space-y-5">
    <PageTitle title={t('connections')} detail={`${connectionItems.length} · ↓ ${formatBytes(connections.data?.download_total)} · ↑ ${formatBytes(connections.data?.upload_total)}`}>
      <div className="flex gap-2"><Button variant="danger" disabled={!connectionItems.some((item) => !item.closed) || close.isPending} onClick={() => close.mutate('')}><Ban size={16} />{t('closeAll')}</Button></div>
    </PageTitle>
    <div className="grid items-start gap-2 md:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_minmax(0,1fr)]">
      <div className="relative min-w-0"><Search className="absolute left-3 top-2.5 text-[var(--muted)]" size={16} /><Input className="pl-9" value={search} onChange={(event) => setSearch(event.target.value)} placeholder={t('search')} /></div>
      <Select mode="multiple" showSearch allowClear popupMatchSelectWidth className="!h-auto min-h-9 min-w-0 py-1" placeholder={t('source')} value={sources} options={sourceOptions} onChange={setSources} />
      <Select mode="multiple" showSearch allowClear popupMatchSelectWidth className="!h-auto min-h-9 min-w-0 py-1" placeholder={t('process')} value={processes} options={processOptions} onChange={setProcesses} />
    </div>
    <Checkbox checked={keepClosed} onChange={(event) => setKeepClosed(event.target.checked)}>{locale === 'zh-CN' ? '保留已关闭连接' : 'Keep closed connections'}</Checkbox>
    <Table<ConnectionRowData> rowKey="id" loading={connections.isLoading} pagination={false} columns={columns} dataSource={rows} scroll={{ x: 1300, y: 'calc(100vh - 230px)' }} locale={{ emptyText: <EmptyState title={t('noData')} detail={t('noDataDetail')} /> }} />
  </div>
}

function connectionFilterOptions(values: string[], selected: string[]) {
  return [...new Set([...values, ...selected])].sort(compareText).map((value) => ({ value, label: value || '-' }))
}

function connectionStart(item: Connection) {
  const value = new Date(item.start || 0).valueOf()
  return Number.isNaN(value) ? 0 : value
}

function connectionTarget(item: Connection) {
  return item.metadata.host || item.metadata.destination_ip || '-'
}

function connectionText(item: Connection) {
  return [item.metadata.host, item.metadata.source_ip, item.metadata.destination_ip, item.metadata.process, item.metadata.process_path, item.rule, ...(item.chains || []), ...(item.chains || []).map(directLabel)].join(' ').toLowerCase()
}
