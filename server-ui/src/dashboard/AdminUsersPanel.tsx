import {
  Button,
  Field,
  Input,
  Modal,
  Password,
  Popconfirm,
  Select,
  Table,
  ToneBadge,
  Tooltip,
  compareDate,
  compareText,
  useToast,
} from '@acme/components'
import { KeyRound, Plus, Trash2 } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useI18n } from '../i18n/provider'
import { useModalState } from '../use-modal-state'
import { adminApi, type AdminUser } from './admin-api'

const roleOrder: Record<AdminUser['role'], number> = {
  user: 0,
  admin: 1,
  superadmin: 2,
}

export function AdminUsersPanel({ currentUserId, canManage }: { currentUserId: string; canManage: boolean }) {
  const { t, date } = useI18n()
  const toast = useToast()
  const roles = [
    { value: 'user', label: t('admin.roleUser') },
    { value: 'admin', label: t('admin.roleAdmin') },
    { value: 'superadmin', label: t('admin.roleSuper') },
  ]
  const [users, setUsers] = useState<AdminUser[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [formError, setFormError] = useState('')
  const [busy, setBusy] = useState(false)
  const [createOpen, setCreateOpen] = useState(false)
  const { value: resetUser, show: setResetUser, close: closeReset, afterOpenChange: finishReset, ...resetModal } =
    useModalState<AdminUser>()
  const [name, setName] = useState('')
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const [role, setRole] = useState<AdminUser['role']>('user')

  const load = async () => {
    setLoading(true)
    setError('')
    try {
      setUsers(await adminApi.users())
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    let active = true
    void adminApi
      .users()
      .then((next) => { if (active) setUsers(next) })
      .catch((reason) => { if (active) setError(reason instanceof Error ? reason.message : String(reason)) })
      .finally(() => { if (active) setLoading(false) })
    return () => { active = false }
  }, [])

  const create = async () => {
    if (!name.trim() || !email.trim() || password.length < 12) {
      setFormError(t('admin.createUserError'))
      return
    }
    setBusy(true)
    setFormError('')
    try {
      await adminApi.createUser({ name: name.trim(), email: email.trim(), password, role })
      setCreateOpen(false)
      toast.success(t('common.created'))
      await load()
    } catch (reason) {
      toast.error(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setBusy(false)
    }
  }

  const updateRole = async (item: AdminUser, next: AdminUser['role']) => {
    setBusy(true)
    try {
      await adminApi.updateRole(item.id, next)
      toast.success(t('common.saved'))
      await load()
    } catch (reason) {
      toast.error(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setBusy(false)
    }
  }

  const reset = async () => {
    if (!resetUser || password.length < 12) {
      setFormError(t('admin.passwordMin'))
      return
    }
    setBusy(true)
    setFormError('')
    try {
      await adminApi.resetPassword(resetUser.id, password)
      closeReset()
      toast.success(t('account.passwordUpdated'))
    } catch (reason) {
      toast.error(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setBusy(false)
    }
  }

  const remove = async (id: string) => {
    setBusy(true)
    try {
      await adminApi.deleteUser(id)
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
      <div className="flex items-center justify-between gap-3">
        <h2 className="text-sm font-semibold">{t('admin.users')}</h2>
        {canManage ? (
          <Button
            variant="primary"
            icon={<Plus size={15} />}
            onClick={() => {
              setFormError('')
              setPassword('')
              setCreateOpen(true)
            }}
          >
            {t('admin.addUser')}
          </Button>
        ) : null}
      </div>
      {error ? (
        <p role="alert" className="text-sm text-red-600">
          {error}{' '}
          <Button size="small" onClick={() => void load()}>{t('common.retry')}</Button>
        </p>
      ) : null}
      <Table<AdminUser>
        rowKey="id"
        loading={loading}
        dataSource={users}
        pagination={false}
        scroll={{ x: 920 }}
        columns={[
          {
            title: t('account.name'),
            width: 180,
            minWidth: 180,
            ellipsis: true,
            sorter: (left, right) => compareText(left.name, right.name),
            render: (_, item) => (
              <Tooltip title={item.name}>
                <span className="block truncate font-medium">{item.name}</span>
              </Tooltip>
            ),
          },
          {
            title: t('common.email'),
            width: 260,
            minWidth: 260,
            ellipsis: true,
            sorter: (left, right) => compareText(left.email, right.email),
            render: (_, item) => (
              <Tooltip title={item.email}>
                <span className="block truncate text-[var(--muted)]">{item.email}</span>
              </Tooltip>
            ),
          },
          {
            title: t('admin.userRole'),
            width: 170,
            minWidth: 170,
            className: 'whitespace-nowrap',
            sorter: (left, right) => roleOrder[left.role] - roleOrder[right.role],
            render: (_, item) =>
              canManage && item.id !== currentUserId && item.role !== 'superadmin' ? (
                <Select
                  size="small"
                  value={item.role}
                  options={roles}
                  disabled={busy}
                  onChange={(next) => void updateRole(item, next as AdminUser['role'])}
                  className="min-w-32"
                />
              ) : (
                <ToneBadge tone={item.role === 'superadmin' || item.role === 'admin' ? 'info' : 'neutral'}>
                  {roles.find((r) => r.value === item.role)?.label}
                </ToneBadge>
              ),
          },
          {
            title: t('admin.lastLogin'),
            width: 180,
            minWidth: 180,
            className: 'whitespace-nowrap text-[var(--muted)] tabular-nums',
            sorter: (left, right) => compareDate(left.lastLoginAt, right.lastLoginAt),
            render: (_, item) => (item.lastLoginAt ? date(item.lastLoginAt) : '—'),
          },
          {
            title: t('common.actions'),
            width: 120,
            minWidth: 120,
            className: 'whitespace-nowrap',
            render: (_, item) =>
              canManage && item.id !== currentUserId && item.role !== 'superadmin' ? (
                <div className="flex gap-1">
                  <Button
                    size="small"
                    variant="ghost"
                    icon={<KeyRound size={14} />}
                    title={t('admin.resetPassword')}
                    aria-label={t('admin.resetPassword')}
                    disabled={busy}
                    onClick={() => {
                      setFormError('')
                      setPassword('')
                      setResetUser(item)
                    }}
                  />
                  <Popconfirm
                    title={t('admin.deleteUser', { name: item.name })}
                    description={t('admin.deleteUserHint')}
                    okText={t('common.delete')}
                    cancelText={t('common.cancel')}
                    okType="danger"
                    onConfirm={() => void remove(item.id)}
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
              ) : null,
          },
        ]}
        locale={{ emptyText: t('common.noData') }}
      />
      <Modal
        open={createOpen}
        afterOpenChange={(open) => {
          if (!open) {
            setName('')
            setEmail('')
            setPassword('')
            setRole('user')
            setFormError('')
          }
        }}
        title={t('admin.addUser')}
        okText={t('common.create')}
        cancelText={t('common.cancel')}
        confirmLoading={busy}
        onCancel={() => { if (!busy) setCreateOpen(false) }}
        onOk={() => void create()}
        closable={!busy}
        cancelButtonProps={{ disabled: busy }}
      >
        <div className="space-y-4">
          {formError ? <p role="alert" className="text-sm text-red-600">{formError}</p> : null}
          <Field label={t('account.name')}><Input value={name} onChange={(event) => setName(event.target.value)} /></Field>
          <Field label={t('common.email')}><Input type="email" value={email} onChange={(event) => setEmail(event.target.value)} /></Field>
          <Field label={t('account.newPassword')}><Password value={password} onChange={(event) => setPassword(event.target.value)} /></Field>
          <Field label={t('admin.userRole')}>
            <Select value={role} options={roles} onChange={(next) => setRole(next as AdminUser['role'])} className="w-full" />
          </Field>
        </div>
      </Modal>
      {resetUser ? (
        <Modal
          {...resetModal}
          afterOpenChange={(open) => {
            finishReset(open)
            if (!open) {
              setPassword('')
              setFormError('')
            }
          }}
          title={`${t('admin.resetPassword')} · ${resetUser.name}`}
          okText={t('admin.resetPassword')}
          cancelText={t('common.cancel')}
          confirmLoading={busy}
          onCancel={() => { if (!busy) closeReset() }}
          onOk={() => void reset()}
          closable={!busy}
          cancelButtonProps={{ disabled: busy }}
        >
          <div className="space-y-4">
            {formError ? <p role="alert" className="text-sm text-red-600">{formError}</p> : null}
            <Field label={t('account.newPassword')}>
              <Password value={password} onChange={(event) => setPassword(event.target.value)} />
            </Field>
          </div>
        </Modal>
      ) : null}
    </div>
  )
}
