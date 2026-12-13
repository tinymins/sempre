import { Button, Card, PageTitle, Spinner, Switch, Tabs, useToast } from '@acme/components'
import { SlidersHorizontal, Ticket, Users } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useI18n } from '../i18n/provider'
import type { ServerUser } from '../server-api'
import { adminApi } from './admin-api'
import { AdminInvitationsPanel } from './AdminInvitationsPanel'
import { AdminUsersPanel } from './AdminUsersPanel'
import type { SystemSettings } from './api'

export function AdminSettingsPage({ user }: { user: ServerUser }) {
  const { t } = useI18n()
  const toast = useToast()
  const [settings, setSettings] = useState<SystemSettings | null>(null)
  const [loading, setLoading] = useState(true)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [tab, setTab] = useState('general')
  const superadmin = user.role === 'superadmin'
  const admin = superadmin || user.role === 'admin'

  const load = async () => {
    setLoading(true)
    setError('')
    try {
      setSettings(await adminApi.settings())
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    if (!admin) return
    let active = true
    void adminApi
      .settings()
      .then((next) => { if (active) setSettings(next) })
      .catch((reason) => { if (active) setError(reason instanceof Error ? reason.message : String(reason)) })
      .finally(() => { if (active) setLoading(false) })
    return () => { active = false }
  }, [admin])

  const update = async (value: boolean) => {
    setBusy(true)
    try {
      setSettings(await adminApi.updateSettings({ allowRegistration: value }))
      toast.success(t('common.saved'))
    } catch (reason) {
      toast.error(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setBusy(false)
    }
  }

  if (!admin) return <Card><p role="alert">{t('admin.forbidden')}</p></Card>

  return (
    <section className="space-y-5">
      <PageTitle title={t('admin.title')} detail={t('admin.subtitle')} />
      <Tabs
        items={[
          { key: 'general', label: t('admin.generalTab'), icon: <SlidersHorizontal size={16} /> },
          { key: 'users', label: t('admin.usersTab'), icon: <Users size={16} /> },
          ...(superadmin ? [{ key: 'invitations', label: t('admin.invitesTab'), icon: <Ticket size={16} /> }] : []),
        ]}
        activeKey={tab}
        onChange={setTab}
      />
      {tab === 'general' && loading ? (
        <Card padding="none" className="grid min-h-36 place-items-center"><Spinner /></Card>
      ) : null}
      {tab === 'general' && error ? (
        <Card>
          <p role="alert" className="text-sm text-red-600">{error}</p>
          <Button size="small" className="mt-2" onClick={() => void load()}>{t('common.retry')}</Button>
        </Card>
      ) : null}
      {tab === 'general' && settings ? (
        <Card title={t('admin.systemSettings')}>
          <div className="flex items-center justify-between gap-4">
            <div>
              <p className="text-sm font-medium">{t('admin.allowRegistration')}</p>
              <p className="mt-0.5 text-xs text-[var(--muted)]">{t('admin.registrationHint')}</p>
            </div>
            <Switch
              aria-label={t('admin.allowRegistration')}
              checked={settings.allowRegistration}
              disabled={busy}
              onChange={(next) => void update(next)}
            />
          </div>
        </Card>
      ) : null}
      {tab === 'users' ? <AdminUsersPanel currentUserId={user.id} canManage={superadmin} /> : null}
      {tab === 'invitations' && superadmin ? <AdminInvitationsPanel /> : null}
    </section>
  )
}
