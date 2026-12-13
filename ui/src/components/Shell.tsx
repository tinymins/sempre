import { useState, type ReactNode } from 'react'
import { NavLink, useLocation } from 'react-router-dom'
import { Activity, Cable, ChartNoAxesCombined, CircleGauge, Cpu, DatabaseZap, Gauge, Globe2, Languages, Library, ListFilter, ListTree, LogOut, Moon, Network, Radar, Router, Rss, ScanSearch, Server, Settings, Sun, Waypoints, X, type LucideIcon } from 'lucide-react'
import { useQuery } from '@tanstack/react-query'
import { ConsoleShell, Tooltip, type ConsoleNavSection } from '@acme/components'
import { OPENWRT_HIDDEN_PATHS } from '../lib/platform'
import { api } from '../lib/api'
import { useI18n } from '../lib/i18n'
import { useSession } from '../lib/session'
import { useTheme } from '../lib/theme'
import type { NetworkSettingsResponse, SystemStatus } from '../lib/types'
import { cn } from '../lib/cn'
import { RuntimeRestartButton } from './RuntimeRestartButton'
import { Badge, Button } from './ui'
import { modeLabel } from './PrivateAccessRuntimePanel'
import { privateAccessMode } from '../lib/privateAccess'
import { networkAutomationDisplayPath } from '../lib/networkAutomation'
import { useUIMode } from '../lib/uiMode'
import { PrivateAccessStatusTag } from './PrivateAccessStatusTag'
import { NetworkAutomationStatusTag } from './NetworkAutomationStatusTag'

export interface ShellNavigationItem {
  path: string
  label: string
  icon: LucideIcon
}

export interface ShellChrome {
  subtitle: string
  statusLabel: string
  statusDetail: string
  statusTone?: 'success' | 'warning' | 'neutral'
  onLogout: () => void
}

const analysisPaths = ['/runtime-status', '/network-test', '/network-diagnostics', '/leak-detection', '/node-test', '/route-table', '/connections', '/traffic', '/rules', '/logs']
const hiddenInSimpleMode = new Set(['/network-automation', '/dns', '/tunnels', '/proxy-settings'])

export function Shell({ children, navigation, chrome }: { children: ReactNode; navigation?: ShellNavigationItem[]; chrome?: ShellChrome }) {
  const { t, locale, setLocale } = useI18n()
  const { session, setSession } = useSession()
  const { mode: uiMode } = useUIMode()
  const { theme, setTheme } = useTheme()
  const location = useLocation()
  const [passwordWarningDismissed, setPasswordWarningDismissed] = useState(false)
  const analysisActive = analysisPaths.includes(location.pathname)

  const system = useQuery({
    queryKey: ['system'],
    queryFn: () => api<SystemStatus>(session!, '/system'),
    enabled: Boolean(session) && !chrome,
    refetchInterval: 5000,
  })
  const network = useQuery({
    queryKey: ['network', 'settings'],
    queryFn: () => api<NetworkSettingsResponse>(session!, '/network/settings'),
    enabled: Boolean(session) && !chrome && !navigation,
  })

  const defaultNavigation: ConsoleNavSection[] = [
    { key: 'overview', items: [{ path: '/', label: t('overview'), icon: CircleGauge }] },
    { key: 'configuration', label: t('navigationConfiguration'), items: [
      { path: '/subscriptions', label: t('navigationSubscriptions'), icon: Rss },
      { path: '/custom-nodes', label: t('customNodes'), icon: Library },
      { path: '/proxy-settings', label: t('proxySettings'), icon: Globe2 },
      { path: '/network-automation', label: t('networkAutomation'), icon: Radar },
    ] },
    { key: 'strategy', label: t('navigationStrategy'), items: [
      { path: '/proxies', label: t('proxies'), icon: Network },
      { path: '/routing-rules', label: t('routingRules'), icon: ListFilter },
    ] },
    { key: 'network', label: t('navigationNetwork'), items: [
      { path: '/dns', label: t('dns'), icon: DatabaseZap },
      { path: '/tunnels', label: t('tunnels'), icon: Waypoints },
      ...(network.data?.settings?.mode === 'gateway' ? [{ path: '/gateway', label: t('gateway'), icon: Router }] : []),
    ] },
    { key: 'analysis', label: t('navigationAnalysis'), icon: ChartNoAxesCombined, collapsible: true, active: analysisActive, items: [
      { path: '/runtime-status', label: t('navigationCoreStatus'), icon: Cpu },
      { path: '/network-diagnostics', label: t('networkDiagnostics'), icon: ScanSearch },
      { path: '/leak-detection', label: t('leakDetection'), icon: ScanSearch },
      { path: '/network-test', label: t('networkTest'), icon: Globe2 },
      { path: '/node-test', label: t('nodeTest'), icon: Gauge },
      { path: '/route-table', label: t('routeTable'), icon: Router },
      { path: '/connections', label: t('connections'), icon: Cable },
      { path: '/traffic', label: t('traffic'), icon: ChartNoAxesCombined },
      { path: '/rules', label: t('navigationEffectiveRules'), icon: ListTree },
      { path: '/logs', label: t('logs'), icon: Activity },
    ] },
    { key: 'system', label: t('navigationSystem'), items: [{ path: '/management', label: t('management'), icon: Settings }] },
  ]

  const simple = !chrome && !navigation && uiMode === 'simple'
  const openwrt = system.data?.capabilities?.openwrt === true
  const sections: ConsoleNavSection[] = navigation
    ? [{ key: 'custom', items: navigation }]
    : defaultNavigation
        .map((section) => ({ ...section, items: section.items.filter((item) => !(simple && hiddenInSimpleMode.has(item.path)) && !(openwrt && OPENWRT_HIDDEN_PATHS.has(item.path))) }))
        .filter((section) => section.items.length > 0)

  const runtime = system.data?.runtime.state || 'stopped'
  const statusLabel = chrome?.statusLabel ?? t('core')
  const statusDetail = chrome?.statusDetail ?? (system.data?.active ? `${system.data.active.core} ${system.data.active.version}` : t('noCore'))
  const statusTone = chrome?.statusTone ?? (runtime === 'running' ? 'success' : runtime === 'idle' ? 'warning' : 'neutral')
  const privateMode = chrome || simple ? null : privateAccessMode(system.data?.private_access)
  const networkPath = chrome || simple ? null : networkAutomationDisplayPath(system.data?.network_automation)
  const networkPathLabel = networkPath === 'direct' ? t('publicDirect') : networkPath === 'proxy' ? t('publicProxy') : networkPath === 'pending' ? t('pendingApply') : networkPath === 'inactive' ? t('privateAccessInactive') : networkPath ? t('privateAccessUnknown') : ''
  const sidebarStatusTags = networkPath || privateMode ? <div className="flex items-center gap-1 py-0.5">{networkPath ? <NetworkAutomationStatusTag status={system.data?.network_automation} path={networkPath} label={networkPathLabel} /> : null}<PrivateAccessStatusTag status={system.data?.private_access} /></div> : undefined
  const collapsedStatusDetail = chrome?.statusDetail ?? `${runtime}${networkPath ? ` · ${networkPathLabel}` : ''}${privateMode ? ` · ${modeLabel(privateMode, t)}` : ''}`
  const dotColor = statusTone === 'success' ? 'bg-emerald-500' : statusTone === 'warning' ? 'bg-amber-500' : 'bg-zinc-400'
  const showPasswordWarning = !chrome && !passwordWarningDismissed && (system.data?.web.password_warning || session?.warning === 'PASSWORD_EMPTY')

  return (
    <ConsoleShell
      brandIcon={<Server size={18} />}
      brandTitle="Sempre"
      brandSubtitle={chrome?.subtitle ?? system.data?.version ?? 'Control plane'}
      sections={sections}
      collapseLabel={t('collapseSidebar')}
      expandLabel={t('expandSidebar')}
      closeLabel={t('close')}
      renderLink={(item, linkProps) => (
        <NavLink key={item.path} to={item.path} end={item.end ?? item.path === '/'} aria-label={linkProps.ariaLabel} title={linkProps.title} onClick={linkProps.onClick} className={({ isActive }) => linkProps.className(isActive)}>
          {linkProps.children}
        </NavLink>
      )}
      sidebarFooter={(collapsed) => (
        <>
          <div className={cn('flex items-center justify-between gap-2 px-2', collapsed && 'lg:hidden')}>
            <span className="truncate text-xs text-[var(--muted)]">{statusLabel}</span>
            <Tooltip placement="top-end" title={sidebarStatusTags}>
              <span aria-label={`${statusLabel}: ${chrome ? statusTone : runtime}`} className={sidebarStatusTags ? 'inline-flex cursor-help' : 'inline-flex'} tabIndex={sidebarStatusTags ? 0 : undefined}>
                <Badge tone={statusTone}>{chrome ? statusTone : runtime}</Badge>
              </span>
            </Tooltip>
          </div>
          {collapsed ? <div className="hidden place-items-center lg:grid" aria-label={`${statusLabel}: ${collapsedStatusDetail}`} title={`${statusLabel}: ${collapsedStatusDetail}`}><span className={cn('size-2.5 rounded-full', dotColor)} /></div> : null}
        </>
      )}
      headerStatus={<><span className={cn('size-2 rounded-full', dotColor)} /><span className="hidden text-[var(--muted)] sm:inline">{statusDetail}</span>{networkPath ? <NetworkAutomationStatusTag status={system.data?.network_automation} path={networkPath} label={networkPathLabel} /> : null}<PrivateAccessStatusTag status={chrome || simple ? undefined : system.data?.private_access} /></>}
      headerActions={<>{!chrome ? <RuntimeRestartButton /> : null}<Button size="icon" variant="ghost" title={t('language')} onClick={() => setLocale(locale === 'zh-CN' ? 'en' : 'zh-CN')}><Languages size={18} /></Button><Button size="icon" variant="ghost" title={t('theme')} onClick={() => setTheme(theme === 'system' ? 'light' : theme === 'light' ? 'dark' : 'system')}>{theme === 'dark' ? <Moon size={18} /> : theme === 'light' ? <Sun size={18} /> : <CircleGauge size={18} />}</Button><Button size="icon" variant="ghost" title={t('logout')} aria-label={t('logout')} onClick={chrome?.onLogout ?? (() => setSession(null))}><LogOut size={18} /></Button></>}
      banner={showPasswordWarning ? <div className="relative border-b border-amber-400/40 bg-amber-400/12 px-10 py-2 text-center text-xs font-medium text-amber-800 dark:text-amber-300">{t('emptyPassword')}<Button className="absolute right-2 top-1/2 size-6 -translate-y-1/2 text-amber-800 hover:bg-amber-400/15 hover:text-amber-900 dark:text-amber-300 dark:hover:text-amber-200" size="icon" variant="ghost" title={t('close')} aria-label={t('close')} onClick={() => setPasswordWarningDismissed(true)}><X size={15} /></Button></div> : null}
    >
      {children}
    </ConsoleShell>
  )
}
