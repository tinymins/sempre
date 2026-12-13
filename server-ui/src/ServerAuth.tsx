import { Button, Card, Field, Input, Password, useToast } from '@acme/components'
import { ArrowRight, Rss } from 'lucide-react'
import { useEffect, useState, type FormEvent } from 'react'
import { useI18n } from './i18n/provider'
import { authConfig, login, register, type ServerUser } from './server-api'

export function ServerAuth({ onAuthenticated }: { onAuthenticated: (user: ServerUser) => void }) {
  const { t } = useI18n()
  const toast = useToast()
  const [email, setEmail] = useState('')
  const [name, setName] = useState('')
  const [password, setPassword] = useState('')
  const [invitationCode, setInvitationCode] = useState(new URLSearchParams(window.location.search).get('invite') ?? '')
  const [mode, setMode] = useState<'login' | 'register'>(invitationCode ? 'register' : 'login')
  const [registration, setRegistration] = useState<{ allowRegistration: boolean; firstUser: boolean } | null>(null)
  const [pending, setPending] = useState(false)
  const [error, setError] = useState('')

  useEffect(() => {
    let active = true
    void authConfig()
      .then((config) => {
        if (!active) return
        setRegistration(config)
        if (config.firstUser) setMode('register')
      })
      .catch((reason) => {
        if (active) setError(reason instanceof Error ? reason.message : String(reason))
      })
    return () => { active = false }
  }, [])

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (mode === 'register' && password.length < 12) { setError(t('auth.passwordMin')); return }
    setPending(true)
    setError('')
    try {
      onAuthenticated(
        mode === 'register'
          ? await register(name.trim(), email.trim(), password, invitationCode.trim() || undefined)
          : await login(email.trim(), password),
      )
    } catch (reason) {
      toast.error(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setPending(false)
    }
  }

  return (
    <main className="grid min-h-screen place-items-center bg-[var(--background)] px-5 py-10 text-[var(--text)]">
      <div className="w-full max-w-md">
        <div className="mb-8 flex items-center gap-3">
          <span className="grid size-11 place-items-center rounded-lg bg-[var(--accent)] text-white">
            <Rss size={21} />
          </span>
          <div>
            <h1 className="text-2xl font-semibold tracking-tight">Sempre Server</h1>
            <p className="text-sm text-[var(--muted)]">
              {registration?.firstUser ? t('auth.firstAdmin') : t('auth.serverSubtitle')}
            </p>
          </div>
        </div>
        <Card>
          <form className="grid gap-4" onSubmit={(event) => void submit(event)}>
            {mode === 'register' ? (
              <Field label={t('account.name')}>
                <Input id="server-name" autoComplete="name" value={name} onChange={(event) => setName(event.target.value)} />
              </Field>
            ) : null}
            <Field label={t('common.email')}>
              <Input
                id="server-email"
                type="email"
                autoComplete="email"
                autoFocus
                value={email}
                onChange={(event) => setEmail(event.target.value)}
              />
            </Field>
            <Field label={t('common.password')}>
              <Password
                id="server-password"
                autoComplete={mode === 'register' ? 'new-password' : 'current-password'}
                value={password}
                onChange={(event) => setPassword(event.target.value)}
              />
            </Field>
            {mode === 'register' && !registration?.firstUser ? (
              <Field label={`${t('auth.inviteCode')}${registration?.allowRegistration ? t('auth.optional') : ''}`}>
                <Input id="server-invite" value={invitationCode} onChange={(event) => setInvitationCode(event.target.value)} />
              </Field>
            ) : null}
            {error ? <p role="alert" className="text-sm text-red-600 dark:text-red-400">{error}</p> : null}
            <Button
              block
              htmlType="submit"
              loading={pending}
              variant="primary"
              icon={!pending ? <ArrowRight size={16} /> : undefined}
              disabled={
                !email.trim() ||
                !password ||
                (mode === 'register' &&
                  (!name.trim() ||
                    password.length < 12 ||
                    (!registration?.firstUser && !registration?.allowRegistration && !invitationCode.trim())))
              }
            >
              {mode === 'register' ? t('auth.createAndLogin') : t('auth.signIn')}
            </Button>
          </form>
          {registration ? (
            <Button
              block
              className="mt-3"
              variant="ghost"
              onClick={() => {
                setMode(mode === 'login' ? 'register' : 'login')
                setError('')
              }}
            >
              {mode === 'login'
                ? registration.allowRegistration || registration.firstUser
                  ? t('auth.register')
                  : t('auth.invitedRegister')
                : t('auth.backToLogin')}
            </Button>
          ) : null}
        </Card>
      </div>
    </main>
  )
}
