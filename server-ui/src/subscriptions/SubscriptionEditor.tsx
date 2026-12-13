import {
  Alert,
  Button,
  Card,
  Form,
  Modal,
  PageTitle,
  Popconfirm,
  Select,
  Spinner,
  TextArea,
  useToast,
} from '@acme/components'
import { EditorProvider, normalizeSource, sourceText, SubscriptionConfigEditor } from '@acme/subscription-editor'
import { parse, type ParseError } from 'jsonc-parser'
import { ArrowLeft, BarChart3, Bug, Eye, Link2, Save } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useI18n } from '../i18n/provider'
import type { MessageKey } from '../i18n/zh-CN'
import { proxyApi, type SubscriptionProxy } from '../proxies/api'
import { ServerApiError } from '../server-api'
import { useModalState } from '../use-modal-state'
import { subscriptionApi } from './api'
import { AuthorizationFields } from './ConfigSections'
import type { Target } from './diagnostic-types'
import { SourceDebug } from './SourceDebug'
import { SubscriptionDebug } from './SubscriptionDebug'
import { SubscriptionLinks } from './SubscriptionLinks'
import { SubscriptionPreview } from './SubscriptionPreview'
import { SubscriptionStats } from './SubscriptionStats'
import {
  draftFromSubscription,
  emptyDraft,
  type Subscription,
  type SubscriptionDefaults,
  type SubscriptionDraft,
  type SubscriptionSource,
  type UserBrief,
} from './types'

interface Props {
  open?: boolean
  id: string | null
  onClose: () => void
  onSaved: (value: Subscription) => void
  targets: Target[]
}

export function SubscriptionEditor({ open = true, id, onClose, onSaved, targets }: Props) {
  const { t, number, locale } = useI18n()
  const toast = useToast()
  const [proxies, setProxies] = useState<SubscriptionProxy[]>([])
  const [proxyError, setProxyError] = useState('')
  const [draft, setDraft] = useState<SubscriptionDraft | null>(null)
  const [saved, setSaved] = useState<Subscription | null>(null)
  const [defaultsResult, setDefaultsResult] = useState<{ key: string; value: SubscriptionDefaults | null; error: string } | null>(null)
  const [previewFormat, setPreviewFormat] = useState('sing-box-v13-openwrt')
  const [defaultsRetry, setDefaultsRetry] = useState(0)
  const [users, setUsers] = useState<UserBrief[] | null>(null)
  const [tab, setTab] = useState('basic')
  const [loading, setLoading] = useState(true)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const [usersError, setUsersError] = useState('')
  const [conflict, setConflict] = useState(false)

  const { value: debugOpen, show: showDebug, close: closeDebug, ...debugModal } = useModalState<true>()
  const { value: linksOpen, show: showLinks, close: closeLinks, ...linksModal } = useModalState<true>()
  const { value: previewOpen, show: showPreview, close: closePreview, ...previewModal } = useModalState<true>()
  const { value: statsOpen, show: showStats, close: closeStats, ...statsModal } = useModalState<true>()
  const { value: sourceDebug, show: setSourceDebug, close: closeSourceDebug, ...sourceDebugModal } =
    useModalState<{ source: Extract<SubscriptionSource, { type: 'url' }>; index: number }>()

  const selectedFormat = targets.find((target) => target.format === previewFormat)?.format ?? targets[0]?.format ?? null
  const defaultsKey = JSON.stringify([id, selectedFormat, defaultsRetry])
  const currentDefaults = open && defaultsResult?.key === defaultsKey ? defaultsResult : null
  const defaults = currentDefaults?.value ?? null
  const defaultsError = currentDefaults?.error ?? ''

  useEffect(() => {
    if (!open) return
    let active = true
    void proxyApi
      .list()
      .then((result) => {
        if (active) {
          setProxies(result.items)
          setProxyError('')
        }
      })
      .catch((reason) => {
        if (active) setProxyError(String(reason))
      })
    void (id ? subscriptionApi.get(id) : Promise.resolve(null))
      .then((subscription) => {
        if (!active) return
        setSaved(subscription)
        setDraft(subscription ? draftFromSubscription(subscription) : emptyDraft())
      })
      .catch((reason) => {
        if (active) setError(reason instanceof Error ? reason.message : String(reason))
      })
      .finally(() => {
        if (active) setLoading(false)
      })
    void subscriptionApi
      .users()
      .then((next) => {
        if (active) setUsers(next)
      })
      .catch((reason) => {
        if (active) setUsersError(reason instanceof Error ? reason.message : String(reason))
      })
    return () => { active = false }
  }, [open, id])

  useEffect(() => {
    if (!open) return
    let active = true
    void subscriptionApi
      .defaults(selectedFormat ?? undefined)
      .then((value) => {
        if (active) setDefaultsResult({ key: defaultsKey, value, error: '' })
      })
      .catch((reason) => {
        if (active) setDefaultsResult({ key: defaultsKey, value: null, error: reason instanceof Error ? reason.message : String(reason) })
      })
    return () => { active = false }
  }, [open, selectedFormat, defaultsKey])

  if (!open) return null

  const retryUsers = async () => {
    setUsersError('')
    try {
      setUsers(await subscriptionApi.users())
    } catch (reason) {
      setUsersError(reason instanceof Error ? reason.message : String(reason))
    }
  }

  const close = () => {
    if (!saving) onClose()
  }

  const update = (patch: Partial<SubscriptionDraft>) => {
    setDraft((current) => (current ? { ...current, ...patch } : current))
    setError('')
  }

  const commitSave = async (confirmShareAssignedNodes: boolean) => {
    if (!draft) return
    const cleaned: SubscriptionDraft = {
      ...draft,
      subscribeItems: draft.subscribeItems?.filter((source) => sourceText(source).trim()) ?? null,
    }
    setSaving(true)
    setError('')
    setConflict(false)
    try {
      const result = id
        ? await subscriptionApi.update(
            id,
            {
              ...(saved?.canManageAuthorization ? cleaned : omitAuthorization(cleaned)),
              ...(confirmShareAssignedNodes ? { confirmShareAssignedNodes: true } : {}),
            },
            saved?.updatedAt ?? '',
          )
        : await subscriptionApi.create(cleaned)
      setSaved(result)
      setDraft(draftFromSubscription(result))
      onSaved(result)
    } catch (reason) {
      if (reason instanceof ServerApiError && reason.status === 409) {
        setConflict(true)
        setError(t('editor.conflict'))
      } else {
        toast.error(reason instanceof Error ? reason.message : String(reason))
      }
    } finally {
      setSaving(false)
    }
  }

  const save = () => {
    if (!draft) return
    const invalidField = invalidJsoncField(draft, saved)
    if (invalidField) {
      setError(t('editor.invalidJsonc', { field: t(invalidField.labelKey) }))
      setTab(invalidField.tab)
      return
    }
    const newlyAuthorized = saved?.canManageAuthorization
      ? draft.authorizedUserIds.filter((userId) => !saved.authorizedUserIds.includes(userId))
      : []
    if (saved && newlyAuthorized.length > 0 && saved.assignedCustomNodes.length > 0) {
      Modal.confirm({
        title: t('editor.shareTitle'),
        content: t('editor.shareDetail', {
          users: number(newlyAuthorized.length),
          nodes: number(saved.assignedCustomNodes.length),
        }),
        okText: t('editor.confirmSave'),
        cancelText: t('common.cancel'),
        onOk: () => commitSave(true),
      })
      return
    }
    void commitSave(false)
  }

  const reload = async () => {
    if (!id) return
    setLoading(true)
    setError('')
    try {
      const current = await subscriptionApi.get(id)
      setSaved(current)
      setDraft(draftFromSubscription(current))
      setConflict(false)
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setLoading(false)
    }
  }

  const heading = id ? saved?.remark || draft?.remark || t('configs.unnamed') : t('configs.new')
  const detail = saved
    ? `${saved.creator.name} · ${t('configs.recentNodesValue', { count: number(saved.cachedNodeCount) })} · ${t('configs.accessCountValue', { count: number(saved.accessCount) })}`
    : t('configs.subtitle')

  return (
    <EditorProvider
      locale={locale}
      subscriptionProxies={proxies}
      messages={{ 'source.fetchMode': t('proxies.sourceLabel'), 'source.modeHelp': t('proxies.sourceHelp') }}
    >
      <section className="space-y-5">
        <PageTitle
          leading={
            <Button size="icon" variant="ghost" aria-label={t('common.cancel')} title={t('common.cancel')} disabled={saving} onClick={close}>
              <ArrowLeft size={18} />
            </Button>
          }
          title={heading}
          detail={detail}
        >
          {saved ? (
            <>
              <Button size="small" icon={<Link2 size={14} />} onClick={() => showLinks(true)}>
                {t('configs.linksButton')}
              </Button>
              <Button size="small" icon={<Eye size={14} />} disabled={targets.length === 0} onClick={() => showPreview(true)}>
                {t('configs.previewButton')}
              </Button>
              <Button size="small" icon={<BarChart3 size={14} />} onClick={() => showStats(true)}>
                {t('configs.statsButton')}
              </Button>
            </>
          ) : null}
          <Button size="small" icon={<Bug size={14} />} disabled={!draft || targets.length === 0 || saving} onClick={() => showDebug(true)}>
            {t('editor.debugDraft')}
          </Button>
          <Button
            variant="primary"
            icon={<Save size={15} />}
            loading={saving}
            disabled={loading || !draft || (saved !== null && !saved.canEdit)}
            onClick={save}
          >
            {t('common.save')}
          </Button>
        </PageTitle>

        {proxyError ? <Alert type="error" showIcon message={proxyError} /> : null}
        {error ? (
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-red-500/30 bg-red-500/8 px-4 py-2.5 text-sm text-red-700 dark:text-red-300" role="alert">
            <span>{error}</span>
            {conflict ? (
              <Popconfirm
                title={t('editor.reloadTitle')}
                description={t('editor.reloadWarning')}
                okText={t('common.confirm')}
                cancelText={t('common.cancel')}
                onConfirm={reload}
              >
                <Button size="small">{t('editor.reloadLatest')}</Button>
              </Popconfirm>
            ) : id && !draft && !loading ? (
              <Button size="small" onClick={() => void reload()}>{t('common.retry')}</Button>
            ) : null}
          </div>
        ) : null}
        {defaultsError ? (
          <div role="alert" className="flex items-center justify-between gap-2 rounded-lg border border-amber-500/30 bg-amber-500/8 px-4 py-2.5 text-sm text-amber-800 dark:text-amber-300">
            <span>{t('editor.inherit')}: {defaultsError}</span>
            <Button size="small" onClick={() => setDefaultsRetry((value) => value + 1)}>{t('common.retry')}</Button>
          </div>
        ) : null}
        {usersError ? (
          <div role="alert" className="flex items-center justify-between gap-2 rounded-lg border border-amber-500/30 bg-amber-500/8 px-4 py-2.5 text-sm text-amber-800 dark:text-amber-300">
            <span>{t('editor.authorizedUsers')}: {usersError}</span>
            <Button size="small" onClick={() => void retryUsers()}>{t('common.retry')}</Button>
          </div>
        ) : null}

        {loading ? (
          <Card padding="none" className="grid min-h-60 place-items-center">
            <Spinner />
          </Card>
        ) : draft ? (
          <Card>
            <Form layout="vertical" autoComplete="off">
              <SubscriptionConfigEditor
                layout="page"
                value={{ ...draft, subscribeItems: draft.subscribeItems ?? [] }}
                defaults={defaults}
                onChange={update}
                activeKey={tab}
                onActiveKeyChange={setTab}
                readOnly={saving || Boolean(saved && !saved.canEdit)}
                nodes={(saved?.assignedCustomNodes ?? []).map((node) => ({
                  id: node.id,
                  name: node.name,
                  label: `${node.name} · ${node.proxyType} · ${node.server}:${node.port}`,
                }))}
                basicExtension={
                  <AuthorizationFields
                    draft={draft}
                    users={users}
                    canManageAuthorization={!id || Boolean(saved?.canManageAuthorization)}
                    update={update}
                  />
                }
                sourceExtension={
                  draft.subscribeUrl !== null ? (
                    <Form.Item label={t('editor.oldSource')}>
                      <TextArea
                        rows={4}
                        value={draft.subscribeUrl}
                        onChange={(event) => update({ subscribeUrl: event.target.value || null })}
                        className="font-mono text-xs"
                      />
                    </Form.Item>
                  ) : null
                }
                dnsPreviewControls={
                  <div className="mb-4 space-y-1 text-sm">
                    <Select
                      value={selectedFormat ?? ''}
                      addonBefore={t('editor.defaultsPreviewFormat')}
                      aria-label={t('editor.defaultsPreviewFormat')}
                      options={
                        targets.length
                          ? targets.map((target) => ({ value: target.format, label: target.format }))
                          : [{ value: '', label: t('editor.defaultsPreviewGeneric') }]
                      }
                      disabled={targets.length === 0}
                      onChange={(next) => setPreviewFormat(String(next))}
                      className="w-full max-w-md"
                    />
                    <p className="text-xs text-[var(--muted)]">{t('editor.defaultsPreviewHint')}</p>
                  </div>
                }
                onDebugSource={(source, index) => {
                  if (source.type === 'url') setSourceDebug({ source, index })
                }}
              />
            </Form>
          </Card>
        ) : null}

        {draft && debugOpen ? (
          <SubscriptionDebug {...debugModal} draft={draft} targets={targets} subscriptionId={saved?.id} onClose={closeDebug} />
        ) : null}
        {sourceDebug ? (
          <SourceDebug
            {...sourceDebugModal}
            source={sourceDebug.source}
            saved={savedSource(saved, sourceDebug.source, sourceDebug.index)}
            onClose={closeSourceDebug}
          />
        ) : null}
        {saved && linksOpen ? <SubscriptionLinks {...linksModal} subscription={saved} targets={targets} onClose={closeLinks} /> : null}
        {saved && previewOpen ? <SubscriptionPreview {...previewModal} subscription={saved} targets={targets} onClose={closePreview} /> : null}
        {saved && statsOpen ? <SubscriptionStats {...statsModal} subscription={saved} onClose={closeStats} /> : null}
      </section>
    </EditorProvider>
  )
}

function omitAuthorization(draft: SubscriptionDraft): Partial<SubscriptionDraft> {
  const rest: Partial<SubscriptionDraft> = { ...draft }
  delete rest.authorizedUserIds
  return rest
}

function savedSource(saved: Subscription | null, source: SubscriptionSource, draftIndex: number) {
  if (!saved?.subscribeItems) return undefined
  const sameSource = (item: SubscriptionSource) =>
    item.enabled === source.enabled &&
    item.url === source.url &&
    item.prefix === source.prefix &&
    item.cacheTtlMinutes === source.cacheTtlMinutes &&
    item.fetchUa === source.fetchUa &&
    item.proxyId === source.proxyId
  const index =
    saved.subscribeItems[draftIndex] && sameSource(saved.subscribeItems[draftIndex])
      ? draftIndex
      : saved.subscribeItems.findIndex(sameSource)
  const matched = saved.subscribeItems[index]
  if (!matched || matched.type === 'raw') return undefined
  const normalized = normalizeSource(matched)
  return normalized.type === 'url' ? { id: saved.id, index, source: normalized } : undefined
}

function invalidJsoncField(draft: SubscriptionDraft, saved: Subscription | null): { labelKey: MessageKey; tab: string } | null {
  const fields = [
    { value: draft.filter, enabled: !draft.useSystemFilter, changed: !saved || draft.filter !== saved.filter || draft.useSystemFilter !== saved.useSystemFilter, labelKey: 'editor.filter', tab: 'sources' },
    { value: draft.ruleList, enabled: !draft.useSystemRuleList, changed: !saved || draft.ruleList !== saved.ruleList || draft.useSystemRuleList !== saved.useSystemRuleList, labelKey: 'editor.tabRules', tab: 'ruleList' },
    { value: draft.group, enabled: !draft.useSystemGroup, changed: !saved || draft.group !== saved.group || draft.useSystemGroup !== saved.useSystemGroup, labelKey: 'editor.tabGroup', tab: 'group' },
    { value: draft.customConfig, enabled: !draft.useSystemCustomConfig, changed: !saved || draft.customConfig !== saved.customConfig || draft.useSystemCustomConfig !== saved.useSystemCustomConfig, labelKey: 'editor.tabCustom', tab: 'customConfig' },
    { value: draft.dnsConfig, enabled: !draft.useSystemDnsConfig, changed: !saved || draft.dnsConfig !== saved.dnsConfig || draft.useSystemDnsConfig !== saved.useSystemDnsConfig, labelKey: 'editor.tabDns', tab: 'dnsConfig' },
    { value: draft.privateAccessConfig, enabled: true, changed: !saved || draft.privateAccessConfig !== saved.privateAccessConfig, labelKey: 'editor.tabPrivate', tab: 'privateAccess' },
    { value: draft.servers, enabled: true, changed: !saved || draft.servers !== saved.servers, labelKey: 'editor.tabServers', tab: 'servers' },
  ]
  for (const field of fields) {
    if (!field.enabled || !field.changed || !field.value?.trim()) continue
    const errors: ParseError[] = []
    parse(field.value, errors, { allowTrailingComma: true })
    if (errors.length) return { labelKey: field.labelKey as MessageKey, tab: field.tab }
  }
  return null
}
