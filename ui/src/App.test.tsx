import { StrictMode } from 'react'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { App } from './App'
import { I18nProvider } from './lib/i18n'
import { SessionProvider } from './lib/session'

vi.mock('./components/RuntimeChart', () => ({ RuntimeChart: () => <div data-testid="runtime-chart" /> }))

const systemStatus = {
  version: '0.2.0',
  commit: 'test',
  date: '2026-08-05',
  mode: 'service',
  service: 'running',
  desired_state: 'running',
  runtime: { state: 'failed' },
  pending: false,
  web: { listen: '127.0.0.1:33211', local_url: 'http://sempre.test', password_set: false, password_warning: true },
  ui: { installed: true },
  capabilities: {},
}

const runtimeStatus = {
  desired_state: 'running',
  runtime_state: 'failed',
  pid: 0,
  uptime_seconds: 0,
  restart_count: 1,
  pending: false,
  last_error: 'exit status 1',
  actions: {
    start: { allowed: true },
    stop: { allowed: true },
    restart: { allowed: true },
  },
}

describe('App', () => {
  beforeEach(() => {
    sessionStorage.clear()
    localStorage.removeItem('sempre.theme')
    localStorage.setItem('sempre.locale', 'en')
    window.location.hash = ''
    document.documentElement.classList.remove('dark')
  })

  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
  })

  it('enters the lazy shell after login under StrictMode when the core is unavailable', async () => {
    vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
      const path = new URL(String(input)).pathname
      if (path.endsWith('/ui/settings')) return Response.json({ ui_mode: 'advanced' })
      if (path === '/api/v1/auth/login') {
        return Response.json({ token: 'session', expires_at: '2099-01-01T00:00:00Z', warning: 'PASSWORD_EMPTY' })
      }
      if (path === '/api/v1/system') return Response.json(systemStatus)
      if (path === '/api/v1/runtime/status') return Response.json(runtimeStatus)
      if (path === '/api/v1/network/test') return Response.json({ checked_at: '2026-08-07T00:00:00Z', results: [] })
      return Response.json({ error: { code: 'NOT_FOUND', message: path } }, { status: 404 })
    }))

    render(
      <StrictMode>
        <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
          <I18nProvider><SessionProvider><App /></SessionProvider></I18nProvider>
        </QueryClientProvider>
      </StrictMode>,
    )

    fireEvent.click(screen.getByRole('button', { name: /Connect/ }))

    expect(await screen.findByRole('link', { name: 'Overview' })).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Analysis & diagnostics' }))
    const navigation = screen.getByRole('navigation')
    const coreStatus = within(navigation).getByRole('link', { name: 'Core Status' })
    expect(coreStatus).toBeInTheDocument()
    expect(screen.getByRole('link', { name: 'Network Test' })).toBeInTheDocument()
    const networkAutomation = screen.getByRole('link', { name: 'Automatic network switching' })
    fireEvent.click(networkAutomation)
    expect(await screen.findByRole('heading', { name: 'Automatic network switching' })).toBeInTheDocument()
    fireEvent.click(coreStatus)
    expect(await screen.findByText('Managed core runtime')).toBeInTheDocument()
    expect(await screen.findByText('exit status 1')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('link', { name: 'Network Test' }))
    expect(await screen.findByRole('heading', { name: 'Network Test' })).toBeInTheDocument()
  })

  it('hides what OpenWrt does not run and sends hidden paths back to the overview', async () => {
    vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
      const path = new URL(String(input)).pathname
      if (path.endsWith('/ui/settings')) return Response.json({ ui_mode: 'simple' })
      if (path === '/api/v1/auth/login') return Response.json({ token: 'session', expires_at: '2099-01-01T00:00:00Z' })
      if (path === '/api/v1/system') return Response.json({ ...systemStatus, capabilities: { openwrt: true } })
      if (path === '/api/v1/network/settings') return Response.json({ settings: { mode: 'gateway' }, gateway_available: false })
      if (path === '/api/v1/cores') return Response.json({ supported: ['sing-box'], catalog: [], installed: [] })
      if (path === '/api/v1/web') return Response.json({ listen: '0.0.0.0:33211', listen_addresses: ['0.0.0.0:33211'], local_url: 'http://sempre.test', password_set: true, password_warning: false, access_urls: [], interfaces: [] })
      return Response.json({ error: { code: 'NOT_FOUND', message: path } }, { status: 404 })
    }))
    render(
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <I18nProvider><SessionProvider><App /></SessionProvider></I18nProvider>
      </QueryClientProvider>,
    )
    fireEvent.click(screen.getByRole('button', { name: /Connect/ }))
    expect(await screen.findByRole('link', { name: 'Overview' })).toBeInTheDocument()
    await waitFor(() => expect(screen.queryByRole('link', { name: 'Tunnels' })).not.toBeInTheDocument())
    expect(screen.queryByText(/^Smart diagnos/i)).not.toBeInTheDocument()
    for (const name of ['Automatic network switching', 'DNS', 'Gateway']) {
      expect(screen.queryByRole('link', { name })).not.toBeInTheDocument()
    }
    expect(screen.getByRole('link', { name: 'Proxy Settings' })).toBeInTheDocument()
    expect(screen.getByRole('link', { name: 'Custom Nodes' })).toBeInTheDocument()
    expect(screen.getByRole('link', { name: 'Gateway Capture' })).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Analysis & diagnostics' }))
    for (const name of ['Leak Detection', 'Network Test']) {
      expect(screen.queryByRole('link', { name })).not.toBeInTheDocument()
    }
    expect(within(screen.getByRole('navigation')).getByRole('link', { name: 'Network Diagnostics' })).toBeInTheDocument()
    expect(within(screen.getByRole('navigation')).getByRole('link', { name: 'Core Status' })).toBeInTheDocument()

    fireEvent.click(within(screen.getByRole('navigation')).getByRole('link', { name: 'Management' }))
    expect(await screen.findByRole('heading', { name: 'Management' })).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Backup & updates' }))
    expect(screen.queryByText('Deployment backup')).not.toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Console' }))
    await screen.findByText('Web')
    expect(screen.queryByText('Run mode')).not.toBeInTheDocument()

    window.location.hash = '#/tunnels'
    await waitFor(() => expect(window.location.hash).toBe('#/'))
  })
})
