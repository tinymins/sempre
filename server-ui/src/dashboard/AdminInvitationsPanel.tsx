import { Button, Card, Field, InputNumber, Popconfirm, Table, ToneBadge, Tooltip, compareText, useToast } from '@acme/components'
import { Copy, Link2, Trash2 } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useI18n } from '../i18n/provider'
import { adminApi, type Invitation } from './admin-api'

function inviteUrl(code: string): string {
  const url = new URL(window.location.href)
  url.searchParams.set('invite', code)
  url.hash = '/subscriptions'
  return url.toString()
}

function invitationStatusRank(item: Invitation): number {
  if (item.usedAt) return 2
  if (item.expiresAt && new Date(item.expiresAt).getTime() <= Date.now()) return 1
  return 0
}

function invitationExpiresTime(item: Invitation): number {
  return item.expiresAt ? new Date(item.expiresAt).valueOf() : Number.POSITIVE_INFINITY
}

export function AdminInvitationsPanel() {
  const { t, date } = useI18n()
  const toast = useToast()
  const [items, setItems] = useState<Invitation[]>([])
  const [hours, setHours] = useState<number | null>(null)
  const [loading, setLoading] = useState(true)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  const load = async () => {
    setLoading(true)
    setError('')
    try {
      setItems(await adminApi.invitations())
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    let active = true
    void adminApi
      .invitations()
      .then((next) => { if (active) setItems(next) })
      .catch((reason) => { if (active) setError(reason instanceof Error ? reason.message : String(reason)) })
      .finally(() => { if (active) setLoading(false) })
    return () => { active = false }
  }, [])

  const copy = async (code: string) => {
    try {
      await navigator.clipboard.writeText(inviteUrl(code))
      toast.success(t('admin.inviteCopied'))
    } catch {
      toast.error(t('common.copyFailed'))
    }
  }

  const create = async () => {
    setBusy(true)
    try {
      const result = await adminApi.createInvitation(hours ?? undefined)
      await load()
      await copy(result.code)
    } catch (reason) {
      toast.error(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setBusy(false)
    }
  }

  const remove = async (id: string) => {
    setBusy(true)
    try {
      await adminApi.deleteInvitation(id)
      toast.success(t('common.deleted'))
      await load()
    } catch (reason) {
      toast.error(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-4">
      <Card>
        <div className="flex flex-wrap items-end gap-3">
          <Field label={t('admin.inviteHours')} className="min-w-60">
            <InputNumber id="invitation-hours" value={hours} min={1} max={8760} onChange={setHours} className="w-full" />
          </Field>
          <Button variant="primary" icon={<Link2 size={15} />} loading={busy} onClick={() => void create()}>
            {t('admin.generateInvite')}
          </Button>
        </div>
      </Card>
      {error ? (
        <p role="alert" className="text-sm text-red-600">
          {error}{' '}
          <Button size="small" onClick={() => void load()}>{t('common.retry')}</Button>
        </p>
      ) : null}
      <Table<Invitation>
        rowKey="id"
        loading={loading}
        dataSource={items}
        pagination={false}
        scroll={{ x: 760 }}
        columns={[
          {
            title: t('admin.inviteCode'),
            minWidth: 240,
            ellipsis: true,
            sorter: (left, right) => compareText(left.code, right.code),
            render: (_, item) => (
              <Tooltip title={item.code}>
                <span className="block truncate font-mono text-xs">{item.code}</span>
              </Tooltip>
            ),
          },
          {
            title: t('common.status'),
            width: 140,
            className: 'whitespace-nowrap',
            sorter: (left, right) => invitationStatusRank(left) - invitationStatusRank(right),
            render: (_, item) => {
              const expired = Boolean(item.expiresAt && new Date(item.expiresAt).getTime() <= Date.now())
              return item.usedAt ? (
                <ToneBadge tone="neutral">{t('admin.inviteUsed')}</ToneBadge>
              ) : expired ? (
                <ToneBadge tone="warning">{t('admin.inviteExpired')}</ToneBadge>
              ) : (
                <ToneBadge tone="success">{t('admin.inviteAvailable')}</ToneBadge>
              )
            },
          },
          {
            title: t('admin.expiresAt'),
            width: 190,
            className: 'whitespace-nowrap text-[var(--muted)] tabular-nums',
            sorter: (left, right) => invitationExpiresTime(left) - invitationExpiresTime(right),
            render: (_, item) => (item.expiresAt ? date(item.expiresAt) : t('common.unlimited')),
          },
          {
            title: t('common.actions'),
            width: 110,
            className: 'whitespace-nowrap',
            render: (_, item) => (
              <div className="flex gap-1">
                <Button
                  size="small"
                  variant="ghost"
                  icon={<Copy size={14} />}
                  title={t('admin.copyInvite')}
                  aria-label={t('admin.copyInvite')}
                  disabled={busy}
                  onClick={() => void copy(item.code)}
                />
                <Popconfirm
                  title={t('admin.deleteInvite')}
                  okText={t('common.delete')}
                  cancelText={t('common.cancel')}
                  onConfirm={() => void remove(item.id)}
                  okType="danger"
                >
                  <Button
                    size="small"
                    variant="ghost"
                    danger
                    icon={<Trash2 size={14} />}
                    title={t('common.delete')}
                    aria-label={t('common.delete')}
                    disabled={busy}
                  />
                </Popconfirm>
              </div>
            ),
          },
        ]}
        locale={{ emptyText: t('common.noData') }}
      />
    </div>
  )
}
