import {
  AcmeContentBoundary,
  Avatar,
  Button,
  Card,
  ConsoleShell,
  Dropdown,
  Spinner,
  ToneBadge,
  Tooltip,
  useToast,
  type ConsoleNavSection,
} from '@acme/components'
import {
  CircleGauge,
  Globe2,
  Languages,
  Library,
  LogOut,
  Moon,
  Rss,
  Settings,
  ShieldCheck,
  Sun,
  UserRound,
} from 'lucide-react'
import { useEffect, useState } from 'react'
import { HashRouter, Link, Navigate, NavLink, Route, Routes, useParams } from 'react-router-dom'
import { AccountSettingsPage } from './dashboard/AccountSettingsPage'
import { AdminSettingsPage } from './dashboard/AdminSettingsPage'
import { OverviewPage } from './dashboard/OverviewPage'
import { accountApi, type AccountSettings } from './dashboard/account-api'
import { applyAppearance } from './dashboard/theme'
import { I18nProvider, useI18n, type LanguageMode } from './i18n/provider'
import { ProxySettingsPage } from './proxies/ProxySettingsPage'
import { ServerAuth } from './ServerAuth'
import {
  logout,
  ServerApiError,
  verifyServerSession,
  type ServerUser,
} from './server-api'
import { CustomNodesPage } from './subscriptions/CustomNodesPage'
import { SubscriptionPage, SubscriptionWorkspacePage } from './subscriptions/SubscriptionPage'

export function App() {
  return (
    <I18nProvider>
      <AcmeContentBoundary>
        <AppContent />
      </AcmeContentBoundary>
    </I18nProvider>
  )
}

function AppContent() {
  const [user, setUser] = useState<ServerUser | null>(null)
  const { setMode, t } = useI18n()
  const [checking, setChecking] = useState(true)
  const [sessionError, setSessionError] = useState('')
  const [retry, setRetry] = useState(0)

  useEffect(() => applyAppearance(user), [user])
  useEffect(() => {
    const mode = user?.settings?.langMode
    setMode(mode === 'zh-CN' || mode === 'zh-TW' || mode === 'en-US' || mode === 'ja-JP' || mode === 'de-DE' ? mode : 'auto')
  }, [user, setMode])

  useEffect(() => {
    let cancelled = false
    void verifyServerSession()
      .then((verified) => {
        if (!cancelled) setUser(verified)
      })
      .catch((reason) => {
        if (cancelled) return
        if (reason instanceof ServerApiError && reason.status === 401) {
          setUser(null)
        } else {
          setSessionError(reason instanceof Error ? reason.message : String(reason))
        }
      })
      .finally(() => {
        if (!cancelled) setChecking(false)
      })
    return () => { cancelled = true }
  }, [retry])

  if (checking) {
    return (
      <main aria-label={t('auth.checking')} className="grid min-h-screen place-items-center bg-[var(--background)]">
        <Spinner className="size-6 text-[var(--accent)]" />
      </main>
    )
  }

  if (sessionError) {
    return (
      <main className="grid min-h-screen place-items-center bg-[var(--background)] p-4">
        <Card className="max-w-md space-y-3">
          <h1 className="text-lg font-semibold">{t('auth.serviceUnavailable')}</h1>
          <p role="alert" className="text-sm text-red-600">{sessionError}</p>
          <Button onClick={() => { setSessionError(''); setChecking(true); setRetry((value) => value + 1) }}>
            {t('common.retry')}
          </Button>
        </Card>
      </main>
    )
  }

  if (!user) {
    return <ServerAuth onAuthenticated={setUser} />
  }

  return (
    <HashRouter>
      <ServerShell user={user} onUserUpdated={setUser} onSignedOut={() => setUser(null)} />
    </HashRouter>
  )
}

function ServerShell({
  user,
  onUserUpdated,
  onSignedOut,
}: {
  user: ServerUser
  onUserUpdated: (user: ServerUser) => void
  onSignedOut: () => void
}) {
  const { t } = useI18n()
  const toast = useToast()
  const isAdmin = user.role === 'admin' || user.role === 'superadmin'
  const settings = (user.settings as AccountSettings | null) ?? {}
  const themeMode = settings.themeMode ?? 'auto'
  const avatarKey = typeof settings.avatarKey === 'string' ? settings.avatarKey : null
  const avatarUrl = avatarKey ? `/api/v1/avatars/${encodeURIComponent(avatarKey)}` : undefined

  const signOut = async () => {
    try {
      await logout()
      onSignedOut()
    } catch (reason) {
      toast.error(t('nav.signOutFailed', { reason: reason instanceof Error ? reason.message : String(reason) }))
    }
  }

  const updatePreference = (patch: Partial<Pick<AccountSettings, 'langMode' | 'themeMode'>>) => {
    const nextSettings: Pick<AccountSettings, 'langMode' | 'themeMode' | 'accentColor'> = {
      langMode: patch.langMode ?? settings.langMode ?? 'auto',
      themeMode: patch.themeMode ?? settings.themeMode ?? 'auto',
      accentColor: settings.accentColor ?? 'emerald',
    }
    onUserUpdated({ ...user, settings: { ...settings, ...nextSettings } })
    void accountApi.update({ settings: nextSettings }).then(onUserUpdated).catch(() => undefined)
  }

  const cycleTheme = () => {
    const next = themeMode === 'auto' ? 'light' : themeMode === 'light' ? 'dark' : 'auto'
    updatePreference({ themeMode: next })
  }

  const languageItems: { key: LanguageMode; label: string }[] = [
    { key: 'auto', label: t('account.auto') },
    { key: 'zh-CN', label: '简体中文' },
    { key: 'zh-TW', label: '繁體中文' },
    { key: 'en-US', label: 'English' },
    { key: 'ja-JP', label: '日本語' },
    { key: 'de-DE', label: 'Deutsch' },
  ]

  const sections: ConsoleNavSection[] = [
    {
      key: 'overview',
      items: [{ path: '/overview', label: t('nav.overview'), icon: CircleGauge }],
    },
    {
      key: 'subscriptions',
      label: t('nav.proxy'),
      items: [
        { path: '/subscriptions', label: t('nav.configSets'), icon: Rss, end: false },
        { path: '/custom-nodes', label: t('nav.customNodes'), icon: Library },
        { path: '/subscription-proxies', label: t('proxies.title'), icon: Globe2 },
      ],
    },
    {
      key: 'system',
      label: t('nav.settings'),
      items: [
        { path: '/settings', label: t('nav.accountSettings'), icon: Settings },
        ...(isAdmin ? [{ path: '/admin', label: t('nav.admin'), icon: ShieldCheck }] : []),
      ],
    },
  ]

  return (
    <ConsoleShell
      storageKey="sempre.server.sidebar.collapsed"
      brandIcon={<Rss size={18} />}
      brandTitle="Sempre Server"
      brandSubtitle={t('nav.brandSubtitle')}
      sections={sections}
      collapseLabel={t('nav.collapseSidebar')}
      expandLabel={t('nav.expandSidebar')}
      menuLabel={t('nav.openMenu')}
      closeLabel={t('common.close')}
      renderLink={(item, linkProps) => (
        <NavLink
          key={item.path}
          to={item.path}
          end={item.end ?? true}
          aria-label={linkProps.ariaLabel}
          title={linkProps.title}
          onClick={linkProps.onClick}
          className={({ isActive }) => linkProps.className(isActive)}
        >
          {linkProps.children}
        </NavLink>
      )}
      sidebarFooter={(collapsed) =>
        collapsed ? (
          <div className="hidden place-items-center lg:grid">
            <Tooltip placement="right" title={`${user.name} (${user.email})`}>
              <Link to="/settings" aria-label={`${user.name} (${user.email})`} className="rounded-full">
                <Avatar src={avatarUrl} alt={user.name} size={30}>{user.name.charAt(0).toUpperCase()}</Avatar>
              </Link>
            </Tooltip>
          </div>
        ) : (
          <Link
            to="/settings"
            className="flex items-center gap-2.5 rounded-md px-2 py-1.5 text-left transition-colors hover:bg-[var(--surface-hover)]"
            aria-label={`${user.name} (${user.email})`}
          >
            <Avatar src={avatarUrl} alt={user.name} size={30}>{user.name.charAt(0).toUpperCase()}</Avatar>
            <span className="min-w-0 flex-1">
              <span className="block truncate text-xs font-medium text-[var(--text)]">{user.name}</span>
              <span className="block truncate text-[11px] text-[var(--muted)]">{user.email}</span>
            </span>
          </Link>
        )
      }
      headerStatus={
        <>
          <span className="size-2 shrink-0 rounded-full bg-emerald-500" />
          <span className="hidden truncate text-[var(--muted)] sm:inline">{user.email}</span>
          {isAdmin ? (
            <ToneBadge tone="info">
              {user.role === 'superadmin' ? t('admin.roleSuper') : t('admin.roleAdmin')}
            </ToneBadge>
          ) : null}
        </>
      }
      headerActions={
        <>
          <Dropdown
            trigger={['click']}
            placement="bottomRight"
            menu={{
              items: languageItems.map((item) => ({
                key: item.key,
                label: item.label,
                onClick: () => updatePreference({ langMode: item.key }),
              })),
            }}
          >
            <Button size="icon" variant="ghost" title={t('account.language')} aria-label={t('account.language')}>
              <Languages size={18} />
            </Button>
          </Dropdown>
          <Button size="icon" variant="ghost" title={t('account.theme')} aria-label={t('account.theme')} onClick={cycleTheme}>
            {themeMode === 'dark' ? <Moon size={18} /> : themeMode === 'light' ? <Sun size={18} /> : <CircleGauge size={18} />}
          </Button>
          <Link to="/settings" title={t('nav.profile')} aria-label={t('nav.profile')} className="inline-flex size-9 items-center justify-center rounded-md text-[var(--muted)] transition-colors hover:bg-[var(--surface-hover)] hover:text-[var(--text)]">
            <UserRound size={18} />
          </Link>
          <Button size="icon" variant="ghost" title={t('nav.signOut')} aria-label={t('nav.signOut')} onClick={() => void signOut()}>
            <LogOut size={18} />
          </Button>
        </>
      }
    >
      <Routes>
        <Route path="/overview" element={<OverviewPage user={user} />} />
        <Route path="/subscriptions" element={<SubscriptionPage />} />
        <Route path="/subscriptions/new" element={<SubscriptionWorkspacePage id={null} />} />
        <Route path="/subscriptions/:id" element={<SubscriptionDeepLink />} />
        <Route path="/custom-nodes" element={<CustomNodesPage currentUserId={user.id} />} />
        <Route path="/subscription-proxies" element={<ProxySettingsPage canManageRules={isAdmin} />} />
        <Route path="/settings" element={<AccountSettingsPage key={`${user.id}:${settings.langMode ?? ''}:${settings.themeMode ?? ''}:${settings.accentColor ?? ''}`} user={user} onUpdated={onUserUpdated} />} />
        <Route path="/settings/general" element={<Navigate to="/settings" replace />} />
        <Route path="/admin" element={isAdmin ? <AdminSettingsPage user={user} /> : <Navigate to="/subscriptions" replace />} />
        <Route path="/" element={<Navigate to="/overview" replace />} />
        <Route path="*" element={<Navigate to="/overview" replace />} />
      </Routes>
    </ConsoleShell>
  )
}

function SubscriptionDeepLink() {
  const { id } = useParams()
  return <SubscriptionWorkspacePage id={id ?? null} />
}
