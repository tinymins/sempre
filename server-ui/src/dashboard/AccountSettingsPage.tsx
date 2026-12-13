import { Avatar, Button, Card, Field, Input, PageTitle, Password, Select, Upload, useToast } from '@acme/components'
import { KeyRound, Palette, Save, Trash2, Upload as UploadIcon, UserRound } from 'lucide-react'
import { useState, type FormEvent } from 'react'
import { useI18n } from '../i18n/provider'
import type { ServerUser } from '../server-api'
import { accountApi, type AccountSettings } from './account-api'

const accentSwatches: Record<NonNullable<AccountSettings['accentColor']>, string> = {
  emerald: '#10b981',
  amber: '#f59e0b',
  rose: '#f43f5e',
  violet: '#8b5cf6',
  blue: '#3b82f6',
  cyan: '#06b6d4',
}

export function AccountSettingsPage({ user, onUpdated }: { user: ServerUser; onUpdated: (user: ServerUser) => void }) {
  const { t } = useI18n()
  const toast = useToast()
  const settings = (user.settings as AccountSettings | null) ?? {}
  const [name, setName] = useState(user.name)
  const [email, setEmail] = useState(user.email)
  const [langMode, setLangMode] = useState<NonNullable<AccountSettings['langMode']>>(settings.langMode ?? 'auto')
  const [themeMode, setThemeMode] = useState<NonNullable<AccountSettings['themeMode']>>(settings.themeMode ?? 'auto')
  const [accentColor, setAccentColor] = useState<NonNullable<AccountSettings['accentColor']>>(settings.accentColor ?? 'emerald')
  const [currentPassword, setCurrentPassword] = useState('')
  const [newPassword, setNewPassword] = useState('')
  const [confirmPassword, setConfirmPassword] = useState('')
  const [busy, setBusy] = useState<'profile' | 'avatar' | 'password' | ''>('')
  const [profileError, setProfileError] = useState('')
  const [passwordError, setPasswordError] = useState('')

  const avatarKey = typeof settings.avatarKey === 'string' ? settings.avatarKey : null
  const avatarUrl = avatarKey ? `/api/v1/avatars/${encodeURIComponent(avatarKey)}` : undefined

  const languageOptions = [
    { value: 'auto', label: t('account.auto') },
    { value: 'zh-CN', label: '简体中文' },
    { value: 'zh-TW', label: '繁體中文' },
    { value: 'en-US', label: 'English' },
    { value: 'ja-JP', label: '日本語' },
    { value: 'de-DE', label: 'Deutsch' },
  ]
  const themeOptions = [
    { value: 'auto', label: t('account.auto') },
    { value: 'light', label: t('account.light') },
    { value: 'dark', label: t('account.dark') },
  ]
  const accentOptions = (['emerald', 'amber', 'rose', 'violet', 'blue', 'cyan'] as const).map((key) => ({
    value: key,
    label: t(`account.${key}`),
  }))

  const saveProfile = async (event: FormEvent) => {
    event.preventDefault()
    if (!name.trim() || !email.trim()) { setProfileError(t('account.missingNameEmail')); return }
    setBusy('profile'); setProfileError('')
    try {
      onUpdated(await accountApi.update({ name: name.trim(), email: email.trim(), settings: { langMode, themeMode, accentColor } }))
      toast.success(t('common.saved'))
    } catch (reason) {
      toast.error(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setBusy('')
    }
  }

  const changePassword = async (event: FormEvent) => {
    event.preventDefault()
    if (newPassword.length < 12) { setPasswordError(t('account.passwordMin')); return }
    if (newPassword !== confirmPassword) { setPasswordError(t('account.passwordMismatch')); return }
    setBusy('password'); setPasswordError('')
    try {
      await accountApi.changePassword(currentPassword, newPassword)
      setCurrentPassword(''); setNewPassword(''); setConfirmPassword('')
      toast.success(t('account.passwordUpdated'))
    } catch (reason) {
      toast.error(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setBusy('')
    }
  }

  const upload = async (file: File, onSuccess?: (response?: unknown) => void, onError?: (error: Error) => void) => {
    setBusy('avatar'); setProfileError('')
    try {
      const result = await accountApi.uploadAvatar(file)
      onUpdated(await accountApi.profile())
      onSuccess?.(result)
      toast.success(t('account.avatarUpdated'))
    } catch (reason) {
      const failure = reason instanceof Error ? reason : new Error(String(reason))
      toast.error(failure.message); onError?.(failure)
    } finally {
      setBusy('')
    }
  }

  const removeAvatar = async () => {
    setBusy('avatar'); setProfileError('')
    try {
      await accountApi.deleteAvatar()
      onUpdated(await accountApi.profile())
      toast.success(t('account.avatarRemoved'))
    } catch (reason) {
      toast.error(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setBusy('')
    }
  }

  return (
    <section className="space-y-5">
      <PageTitle title={t('account.title')} detail={t('account.subtitle')} />
      <div className="grid items-start gap-4 xl:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
        <form className="space-y-4" onSubmit={(event) => void saveProfile(event)}>
          <Card title={<span className="flex items-center gap-2"><UserRound size={16} className="text-[var(--accent-text)]" />{t('account.profile')}</span>}>
            <div className="space-y-4">
              <div className="flex flex-wrap items-center gap-4">
                <Avatar src={avatarUrl} alt={user.name} size={56}>{user.name.charAt(0).toUpperCase()}</Avatar>
                <div className="space-y-1.5">
                  <div className="flex flex-wrap items-center gap-2">
                    <Upload accept="image/png,image/jpeg,image/webp,image/gif" disabled={Boolean(busy)} showUploadList={false} beforeUpload={(file) => { if (file.size > 5 * 1024 * 1024) { setProfileError(t('account.avatarMax')); return false } return true }} customRequest={({ file, onSuccess, onError }) => { void upload(file, onSuccess, onError) }}>
                      <Button size="small" icon={<UploadIcon size={14} />} loading={busy === 'avatar'} disabled={Boolean(busy)}>{t('account.uploadAvatar')}</Button>
                    </Upload>
                    {avatarKey ? <Button size="small" danger icon={<Trash2 size={14} />} disabled={Boolean(busy)} onClick={() => void removeAvatar()}>{t('account.removeAvatar')}</Button> : null}
                  </div>
                  <p className="text-xs text-[var(--muted)]">{t('account.avatarMax')}</p>
                </div>
              </div>
              <div className="grid gap-4 sm:grid-cols-2">
                <Field label={t('account.name')}><Input value={name} onChange={(event) => setName(event.target.value)} /></Field>
                <Field label={t('account.email')}><Input type="email" value={email} onChange={(event) => setEmail(event.target.value)} /></Field>
              </div>
            </div>
          </Card>

          <Card title={<span className="flex items-center gap-2"><Palette size={16} className="text-[var(--accent-text)]" />{t('account.appearance')}</span>}>
            <div className="space-y-4">
              <div className="grid gap-4 sm:grid-cols-2">
                <Field label={t('account.language')}><Select value={langMode} options={languageOptions} onChange={(next) => setLangMode(next as NonNullable<AccountSettings['langMode']>)} className="w-full" /></Field>
                <Field label={t('account.theme')}><Select value={themeMode} options={themeOptions} onChange={(next) => setThemeMode(next as NonNullable<AccountSettings['themeMode']>)} className="w-full" /></Field>
              </div>
              <Field label={t('account.accent')} hint={t('account.appearanceHint')}>
                <div className="flex flex-wrap gap-2">
                  {accentOptions.map((option) => (
                    <button
                      key={option.value}
                      type="button"
                      onClick={() => setAccentColor(option.value)}
                      className={`inline-flex h-8 items-center gap-2 rounded-md border px-2.5 text-xs font-medium transition-colors ${accentColor === option.value ? 'border-[var(--accent)] bg-[var(--accent-subtle)] text-[var(--text)]' : 'border-[var(--border)] bg-[var(--surface)] text-[var(--muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text)]'}`}
                    >
                      <span className="size-3 rounded-full" style={{ backgroundColor: accentSwatches[option.value] }} />
                      {option.label}
                    </button>
                  ))}
                </div>
              </Field>
              {profileError ? <p role="alert" className="text-sm text-red-600 dark:text-red-400">{profileError}</p> : null}
              <div className="flex justify-end">
                <Button htmlType="submit" variant="primary" icon={<Save size={15} />} loading={busy === 'profile'} disabled={Boolean(busy)}>{t('account.saveProfile')}</Button>
              </div>
            </div>
          </Card>
        </form>

        <Card title={<span className="flex items-center gap-2"><KeyRound size={16} className="text-[var(--accent-text)]" />{t('account.changePassword')}</span>}>
          <form className="space-y-4" onSubmit={(event) => void changePassword(event)}>
            <Field label={t('account.currentPassword')}><Password autoComplete="current-password" value={currentPassword} onChange={(event) => setCurrentPassword(event.target.value)} /></Field>
            <Field label={t('account.newPassword')}><Password autoComplete="new-password" value={newPassword} onChange={(event) => setNewPassword(event.target.value)} /></Field>
            <Field label={t('account.confirmPassword')}><Password autoComplete="new-password" value={confirmPassword} onChange={(event) => setConfirmPassword(event.target.value)} /></Field>
            {passwordError ? <p role="alert" className="text-sm text-red-600 dark:text-red-400">{passwordError}</p> : null}
            <div className="flex justify-end">
              <Button htmlType="submit" variant="primary" loading={busy === 'password'} disabled={Boolean(busy) || !currentPassword || newPassword.length < 12 || !confirmPassword}>{t('account.updatePassword')}</Button>
            </div>
          </form>
        </Card>
      </div>
    </section>
  )
}
