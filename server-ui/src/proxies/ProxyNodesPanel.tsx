import { Alert, Button, Popconfirm, Table, ToneBadge, compareDate, compareText, useToast } from '@acme/components'
import { Pencil, Power, Trash2, Zap } from 'lucide-react'
import { forwardRef, useCallback, useEffect, useImperativeHandle, useState } from 'react'
import { useI18n } from '../i18n/provider'
import type { MessageKey } from '../i18n/zh-CN'
import { subscriptionApi } from '../subscriptions/api'
import type { CustomNode } from '../subscriptions/types'
import { useModalState } from '../use-modal-state'
import { proxyApi, type ProxyInput, type SubscriptionProxy } from './api'
import { ProxyEditor } from './ProxyEditor'

type ProxyRow = SubscriptionProxy | { id: 'system'; builtin: true }
const builtin = (row: ProxyRow): row is { id: 'system'; builtin: true } => 'builtin' in row
const empty: ProxyInput = { name: '', content: '', engine: null, enabled: true }

export interface ProxyNodesPanelHandle {
  refresh: () => void
  create: () => void
}

export const ProxyNodesPanel = forwardRef<
  ProxyNodesPanelHandle,
  { onStateChange?: (state: { configured: boolean; busy: boolean }) => void }
>(function ProxyNodesPanel({ onStateChange }, ref) {
  const { t, date } = useI18n()
  const toast = useToast()
  const [items, setItems] = useState<SubscriptionProxy[] | null>(null)
  const [configured, setConfigured] = useState(false)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState<string | null>(null)
  const { value: editing, show: setEditing, close: closeEditor, ...editorModal } =
    useModalState<{ id: string | null; input: ProxyInput }>()
  const [nodes, setNodes] = useState<CustomNode[]>([])

  const refresh = useCallback(async () => {
    try {
      const result = await proxyApi.list()
      setItems(result.items)
      setConfigured(result.configured)
      setError('')
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason))
    }
  }, [])

  useEffect(() => {
    onStateChange?.({ configured, busy: busy !== null })
  }, [busy, configured, onStateChange])

  useEffect(() => {
    const initialLoad = window.setTimeout(() => void refresh(), 0)
    const timer = window.setInterval(() => {
      if (!document.hidden) void refresh()
    }, 5000)
    return () => {
      window.clearTimeout(initialLoad)
      window.clearInterval(timer)
    }
  }, [refresh])

  const action = async (id: string, task: () => Promise<unknown>) => {
    setBusy(id)
    try {
      await task()
      await refresh()
    } catch (reason) {
      toast.error(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setBusy(null)
    }
  }

  const open = useCallback(
    async (proxy?: SubscriptionProxy) => {
      setBusy(proxy?.id ?? 'new')
      try {
        const [result, nodeChoices] = await Promise.all([
          proxy ? proxyApi.edit(proxy.id) : Promise.resolve(null),
          subscriptionApi.customNodes(),
        ])
        setNodes(nodeChoices)
        setEditing({
          id: proxy?.id ?? null,
          input: result
            ? {
                name: result.name,
                content: result.content,
                customNodeId: result.customNodeId,
                engine: result.engine,
                enabled: result.enabled,
              }
            : { ...empty },
        })
      } catch (reason) {
        toast.error(reason instanceof Error ? reason.message : String(reason))
      } finally {
        setBusy(null)
      }
    },
    [setEditing, toast],
  )

  useImperativeHandle(
    ref,
    () => ({
      refresh: () => void refresh(),
      create: () => void open(),
    }),
    [open, refresh],
  )

  return (
    <section className="min-w-0 space-y-4">
      {error ? <p role="alert" className="text-sm text-red-600">{error}</p> : null}
      {items !== null && !configured ? <Alert type="warning" showIcon message={t('proxies.notConfigured')} /> : null}
      <Table<ProxyRow>
        size="small"
        rowKey="id"
        loading={items === null && !error}
        dataSource={[{ id: 'system', builtin: true }, ...(items ?? [])]}
        pagination={false}
        scroll={{ x: 860 }}
        columns={[
          {
            title: t('proxies.name'),
            minWidth: 180,
            sorter: (left, right) =>
              compareText(
                builtin(left) ? t('proxies.system') : left.name,
                builtin(right) ? t('proxies.system') : right.name,
              ),
            render: (_, row) =>
              builtin(row) ? (
                <div className="flex items-center gap-2">
                  <span className="font-medium">{t('proxies.system')}</span>
                  <ToneBadge>{t('proxies.builtin')}</ToneBadge>
                </div>
              ) : (
                <span className="block max-w-64 truncate font-medium" title={row.name}>
                  {row.name}
                </span>
              ),
          },
          {
            title: `${t('common.protocol')} / ${t('proxies.engine')}`,
            width: 160,
            sorter: (left, right) =>
              compareText(
                builtin(left) ? '' : `${left.protocol} / ${left.engine}`,
                builtin(right) ? '' : `${right.protocol} / ${right.engine}`,
              ),
            render: (_, row) => (builtin(row) ? '—' : `${row.protocol} / ${row.engine}`),
          },
          {
            title: t('common.status'),
            width: 130,
            sorter: (left, right) =>
              compareText(
                builtin(left) ? '' : t(`proxies.status.${left.status}` as MessageKey),
                builtin(right) ? '' : t(`proxies.status.${right.status}` as MessageKey),
              ),
            render: (_, row) =>
              builtin(row) ? (
                '—'
              ) : (
                <span title={row.lastError ?? undefined}>
                  <ToneBadge tone={row.status === 'running' ? 'success' : row.lastError ? 'danger' : 'neutral'}>
                    {t(`proxies.status.${row.status}` as MessageKey)}
                  </ToneBadge>
                </span>
              ),
          },
          {
            title: t('proxies.referenceCount'),
            width: 90,
            className: 'tabular-nums',
            sorter: (left, right) =>
              (builtin(left) ? -1 : left.referenceCount) - (builtin(right) ? -1 : right.referenceCount),
            render: (_, row) =>
              builtin(row) ? '—' : <span title={t('proxies.references', { count: row.referenceCount })}>{row.referenceCount}</span>,
          },
          {
            title: t('proxies.checked'),
            width: 170,
            className: 'text-[var(--muted)] tabular-nums',
            sorter: (left, right) =>
              compareDate(builtin(left) ? '' : left.checkedAt, builtin(right) ? '' : right.checkedAt),
            render: (_, row) => (builtin(row) || !row.checkedAt ? '—' : date(row.checkedAt)),
          },
          {
            title: t('common.actions'),
            width: 160,
            render: (_, row) =>
              builtin(row) ? (
                '—'
              ) : (
                <div className="flex items-center gap-1">
                  <Button
                    size="small"
                    variant="ghost"
                    icon={<Zap size={14} />}
                    title={t('proxies.test')}
                    aria-label={t('proxies.test')}
                    disabled={!row.enabled || busy !== null}
                    loading={busy === row.id}
                    onClick={() =>
                      void action(row.id, async () => {
                        const result = await proxyApi.test(row.id)
                        toast.success(t('proxies.testSuccess', { ms: result.elapsedMs }))
                      })
                    }
                  />
                  {row.canEdit ? (
                    <>
                      <Button
                        size="small"
                        variant="ghost"
                        icon={<Pencil size={14} />}
                        title={t('common.edit')}
                        aria-label={t('common.edit')}
                        disabled={busy !== null}
                        onClick={() => void open(row)}
                      />
                      <Button
                        size="small"
                        variant="ghost"
                        icon={<Power size={14} />}
                        title={t(row.enabled ? 'proxies.disable' : 'proxies.enable')}
                        aria-label={t(row.enabled ? 'proxies.disable' : 'proxies.enable')}
                        disabled={busy !== null}
                        onClick={() =>
                          void action(row.id, () =>
                            proxyApi.save(row.id, { name: row.name, engine: row.engine, enabled: !row.enabled }),
                          )
                        }
                      />
                      <Popconfirm
                        title={t('proxies.deleteConfirm')}
                        description={t('proxies.deleteHelp')}
                        onConfirm={() => action(row.id, () => proxyApi.remove(row.id))}
                      >
                        <Button
                          size="small"
                          variant="ghost"
                          danger
                          icon={<Trash2 size={14} />}
                          title={t('common.delete')}
                          aria-label={t('common.delete')}
                          disabled={busy !== null || row.referenceCount > 0}
                        />
                      </Popconfirm>
                    </>
                  ) : null}
                </div>
              ),
          },
        ]}
      />
      <p className="text-xs text-[var(--muted)]">{t('proxies.systemHelp')}</p>
      {editing ? (
        <ProxyEditor
          {...editorModal}
          id={editing.id}
          initial={editing.input}
          nodes={nodes}
          onSaved={refresh}
          onClose={closeEditor}
        />
      ) : null}
    </section>
  )
})
