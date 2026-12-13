import { Button, Checkbox, Field, Input, Modal, Select, TextArea } from '@acme/components'
import { defaultManualProxyContent as defaultManualContent } from '@acme/subscription-editor'
import { useState } from 'react'
import { useI18n } from '../i18n/provider'
import type { CustomNode } from '../subscriptions/types'
import type { ModalLifecycleProps } from '../use-modal-state'
import { proxyApi, type ProxyInput } from './api'
import { ManualProxyFields } from './ManualProxyFields'

type Mode = 'custom-node' | 'import' | 'manual'
const payload = (input: ProxyInput, mode: Mode): ProxyInput =>
  mode === 'custom-node'
    ? { ...input, name: input.name.trim(), content: undefined }
    : { ...input, name: input.name.trim(), customNodeId: null }
const same = (a: ProxyInput, b: ProxyInput) => JSON.stringify(a) === JSON.stringify(b)

export function ProxyEditor({
  open,
  afterOpenChange,
  id,
  initial,
  nodes,
  onSaved,
  onClose,
}: {
  id: string | null
  initial: ProxyInput
  nodes: CustomNode[]
  onSaved: () => Promise<void>
  onClose: () => void
} & ModalLifecycleProps) {
  const { t } = useI18n()
  const initialMode = initial.customNodeId || !id ? 'custom-node' : 'import'
  const [input, setInput] = useState(initial)
  const [mode, setMode] = useState<Mode>(initialMode)
  const original = payload(initial, initialMode)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const patch = (next: Partial<ProxyInput>) => setInput((current) => ({ ...current, ...next }))

  const save = async () => {
    if (saving) return
    const next = payload(input, mode)
    if (!next.name || (!next.customNodeId && !next.content?.trim())) {
      setError(t(!next.name ? 'proxies.namePlaceholder' : 'proxies.selectCustomNode'))
      return
    }
    if (id && same(next, original)) {
      onClose()
      return
    }
    const configUnchanged =
      next.engine === original.engine && next.content === original.content && next.customNodeId === original.customNodeId
    const request = id && configUnchanged ? { name: next.name, engine: next.engine, enabled: next.enabled } : next
    setSaving(true)
    setError('')
    try {
      await proxyApi.save(id, request)
      await onSaved()
      onClose()
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setSaving(false)
    }
  }

  return (
    <Modal
      open={open}
      afterOpenChange={afterOpenChange}
      title={t(id ? 'proxies.edit' : 'proxies.add')}
      onCancel={() => {
        if (!saving) onClose()
      }}
      closable={!saving}
      keyboard={!saving}
      footer={
        <div className="flex justify-end gap-2 pt-4">
          <Button disabled={saving} onClick={onClose}>{t('common.cancel')}</Button>
          <Button variant="primary" loading={saving} onClick={() => void save()}>
            {t(id ? 'common.save' : 'proxies.add')}
          </Button>
        </div>
      }
    >
      <div className="space-y-4">
        {error ? <p role="alert" className="text-sm text-red-600">{error}</p> : null}
        <Field label={t('proxies.name')}>
          <Input disabled={saving} value={input.name} onChange={(event) => patch({ name: event.target.value })} placeholder={t('proxies.namePlaceholder')} />
        </Field>
        <Field label={t('proxies.engine')}>
          <Select
            disabled={saving}
            value={input.engine ?? 'auto'}
            options={[
              { value: 'auto', label: t('proxies.engineAuto') },
              { value: 'sing-box', label: 'sing-box' },
              { value: 'xray', label: 'Xray' },
            ]}
            onChange={(value) => patch({ engine: value === 'auto' ? null : (value as ProxyInput['engine']) })}
            className="w-full"
          />
        </Field>
        <Field label={t('proxies.inputMode')}>
          <Select
            disabled={saving}
            value={mode}
            options={[
              { value: 'custom-node', label: t('proxies.fromCustomNode') },
              { value: 'import', label: t('proxies.import') },
              { value: 'manual', label: t('proxies.manual') },
            ]}
            onChange={(value) => {
              const nextMode = value as Mode
              if (nextMode === 'manual') patch({ content: defaultManualContent() })
              setMode(nextMode)
            }}
            className="w-full"
          />
        </Field>
        {mode === 'custom-node' ? (
          <Field label={t('proxies.customNode')} hint={t(nodes.length ? 'proxies.customNodeHelp' : 'proxies.customNodesEmpty')}>
            <Select
              disabled={saving}
              value={input.customNodeId ?? undefined}
              placeholder={t('proxies.selectCustomNode')}
              options={nodes.map((node) => ({ value: node.id, label: `${node.name} · ${node.proxyType}` }))}
              onChange={(value) => patch({ customNodeId: String(value) })}
              className="w-full"
            />
          </Field>
        ) : (
          <>
            {mode === 'manual' ? (
              <ManualProxyFields disabled={saving} onChange={(content) => patch({ content })} />
            ) : (
              <Field label={t('proxies.configuration')} hint={t('proxies.configurationHelp')}>
                <TextArea
                  disabled={saving}
                  placeholder={t('proxies.configurationPlaceholder')}
                  rows={8}
                  value={input.content ?? ''}
                  onChange={(event) => patch({ content: event.target.value })}
                  className="font-mono text-xs"
                />
              </Field>
            )}
            {mode === 'manual' ? <p className="text-xs text-[var(--muted)]">{t('proxies.configurationHelp')}</p> : null}
          </>
        )}
        <Checkbox disabled={saving} checked={input.enabled} onChange={(event) => patch({ enabled: event.target.checked })}>
          {t('proxies.enabled')}
        </Checkbox>
      </div>
    </Modal>
  )
}
