import type { ModalLifecycleProps } from '../use-modal-state'
import { Button, Collapse, Field, Modal, Select, Spinner, Table, ToneBadge, Tooltip, compareText } from '@acme/components'
import { useEffect, useRef, useState } from 'react'
import { proxyApi, type SubscriptionProxy } from '../proxies/api'
import { subscriptionApi } from './api'
import type { DebugStage, SourceDebugResult } from './diagnostic-types'
import type { SubscriptionSource } from './types'
import { useI18n } from '../i18n/provider'
import { DiagnosticTimeline } from './DiagnosticTimeline'
import { DiagnosticValue } from './DiagnosticValue'
import { diagnosticText } from './diagnostic-locale'
import { ServerCodeBlock } from '../ServerCodeBlock'

export function SourceDebug({ open, afterOpenChange, source, saved, onClose }: { source: Extract<SubscriptionSource, { type: 'url' }>; saved?: { id: string; index: number; source: Extract<SubscriptionSource, { type: 'url' }> }; onClose: () => void } & ModalLifecycleProps) {
  const { t, number, locale } = useI18n()
  const [proxies, setProxies] = useState<SubscriptionProxy[]>([])
  const [mode, setMode] = useState<'bypass-cache' | 'production'>(saved ? 'production' : 'bypass-cache')
  const [result, setResult] = useState<SourceDebugResult | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  useEffect(() => { void proxyApi.list().then(result => setProxies(result.items)).catch(reason => setError(String(reason))) }, [])
  const [progress, setProgress] = useState<DebugStage[]>([])
  const requestId = useRef(0)
  const controller = useRef<AbortController | null>(null)
  useEffect(() => () => { requestId.current += 1; controller.current?.abort() }, [])
  const stop = () => {
    requestId.current += 1
    controller.current?.abort()
    controller.current = null
    setLoading(false)
  }
  const run = async () => {
    controller.current?.abort()
    const currentRequest = ++requestId.current
    const nextController = new AbortController()
    controller.current = nextController
    setLoading(true)
    setError('')
    setResult(null)
    setProgress([])
    try {
      const next = await subscriptionApi.debugSource(source, mode, nextController.signal, (stage) => {
        if (requestId.current === currentRequest && !nextController.signal.aborted) setProgress((items) => [...items, stage])
      }, saved)
      if (requestId.current === currentRequest && !nextController.signal.aborted) {
        setResult(next)
        setProgress(next.stages)
      }
    } catch (reason) {
      if (requestId.current === currentRequest && !nextController.signal.aborted) setError(reason instanceof Error ? reason.message : String(reason))
    } finally {
      if (requestId.current === currentRequest && !nextController.signal.aborted) {
        controller.current = null
        setLoading(false)
      }
    }
  }
  const displayedSource = mode === 'production' && saved ? saved.source : source
  return <Modal open={open} afterOpenChange={afterOpenChange} title={t('sourceDebug.title', { name: displayedSource.remark || displayedSource.url })} size="large" footer={null} onCancel={() => { stop(); onClose() }}>
    <div className="space-y-4">
      <p className="truncate text-xs text-[var(--muted)]" title={displayedSource.url}>{displayedSource.url}</p>
      <p className="text-xs text-[var(--muted)]">{saved ? t('sourceDebug.savedHint') : t('sourceDebug.draftHint')}</p>
      <dl className="grid grid-cols-2 gap-2 rounded border border-[var(--border)] p-3 text-xs md:grid-cols-4">
        <div className="min-w-0"><dt className="text-[var(--muted)]">User-Agent</dt><dd className="break-words">{displayedSource.fetchUa || 'clash.meta'}</dd></div>
        <div><dt className="text-[var(--muted)]">{t('proxies.sourceLabel')}</dt><dd>{displayedSource.proxyId ? proxies.find(proxy => proxy.id === displayedSource.proxyId)?.name ?? t('proxies.unavailable') : t('relay.direct')}</dd></div>
        <div><dt className="text-[var(--muted)]">{diagnosticText(locale, 'cacheTtlMinutes')}</dt><dd>{number(displayedSource.cacheTtlMinutes ?? 60)}</dd></div>
        <div className="min-w-0"><dt className="text-[var(--muted)]">{diagnosticText(locale, 'prefix')}</dt><dd className="break-words">{displayedSource.prefix || '—'}</dd></div>
      </dl>
      <div className="flex items-end gap-2"><Field label={t('sourceDebug.mode')} className="min-w-48 flex-1">
        <Select value={mode} disabled={loading} options={[{ value: 'bypass-cache', label: t('sourceDebug.bypass') }, ...(saved ? [{ value: 'production', label: t('sourceDebug.production') }] : [])]} onChange={(next) => { stop(); setMode(next as typeof mode); setResult(null); setProgress([]); setError('') }} className="w-full" />
      </Field><Button variant="primary" loading={loading} onClick={() => void run()}>{t('sourceDebug.run')}</Button>{loading ? <Button onClick={stop}>{t('debug.cancel')}</Button> : null}</div>
      {error ? <p role="alert" className="text-sm text-red-600">{error}</p> : null}
      {loading ? <div className="grid min-h-16 place-items-center"><Spinner /></div> : null}
      {progress.length ? <section className="space-y-2"><h3 className="text-sm font-semibold">{t('debug.stages')}</h3>
        <DiagnosticTimeline stages={progress} />
      </section> : null}
      {result ? <>
        <div className="flex flex-wrap gap-2 text-sm">
          <ToneBadge tone={result.status && result.status >= 400 ? 'danger' : 'info'}>{result.status === null ? result.cacheState === 'fresh' ? t('sourceDebug.cacheHit') : t('sourceDebug.noHttp') : `HTTP ${result.status}`}</ToneBadge>
          <ToneBadge tone={result.cached ? 'success' : 'neutral'}>{t('sourceDebug.cache', { state: result.cacheState })}</ToneBadge>
          <ToneBadge>{diagnosticText(locale, 'elapsedMs')}: {number(result.elapsedMs)} ms</ToneBadge><ToneBadge>{number(result.bodyBytes)} B</ToneBadge>
        </div>
        <p className="break-words text-xs text-[var(--muted)]">{t('sourceDebug.summary', { status: result.ok ? t('common.completed') : t('common.failed'), ua: result.ua, count: number(result.nodeCount) })}</p>
        {result.warning ? <p className="text-xs text-amber-700">{result.warning}</p> : null}
        <Collapse size="small" items={[
          { key: 'diagnostics', label: t('sourceDebug.diagnostics'), children: <DiagnosticValue value={result.diagnostics} /> },
          ...(Object.keys(result.responseHeaders).length ? [{ key: 'headers', label: t('sourceDebug.headers'), children: <DiagnosticValue value={result.responseHeaders} /> }] : []),
          ...(result.raw ? [{ key: 'raw', label: `${t('sourceDebug.raw')}${result.rawTruncated ? t('sourceDebug.truncated') : ''}`, children: <ServerCodeBlock value={result.raw} language="TEXT" maxHeight={280} wrap /> }] : []),
          ...(result.decodedText ? [{ key: 'decodedText', label: `${t('sourceDebug.decodedText')}${result.decodedTextTruncated ? t('sourceDebug.truncated') : ''}`, children: <ServerCodeBlock value={result.decodedText} language="TEXT" maxHeight={280} wrap /> }] : []),
          ...(result.decoded.length ? [{ key: 'decoded', label: t('sourceDebug.decoded', { count: number(result.decoded.length) }), children: <DiagnosticValue value={result.decoded} /> }] : []),
        ]} />
        <Table rowKey={(_, index) => String(index)} dataSource={result.nodes} pagination={false} size="small" scroll={{ x: 600 }} columns={[
          { title: t('common.name'), width: 260, minWidth: 260, ellipsis: true, sorter: (left, right) => compareText(left.name, right.name), render: (_, node) => <Tooltip title={node.name}><span className="block truncate">{node.name}</span></Tooltip> },
          { title: t('common.protocol'), width: 110, minWidth: 110, sorter: (left, right) => compareText(left.type, right.type), render: (_, node) => <span className="whitespace-nowrap">{node.type}</span> },
          { title: t('common.server'), width: 220, minWidth: 220, ellipsis: true, sorter: (left, right) => compareText(left.server, right.server) || left.port - right.port, render: (_, node) => <Tooltip title={`${node.server}:${node.port}`}><span className="block truncate font-mono text-xs">{node.server}:{node.port}</span></Tooltip> },
        ]} locale={{ emptyText: t('common.noData') }} />
      </> : null}
    </div>
  </Modal>
}
