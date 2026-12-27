import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { MemoryRouter, Route, Routes, useLocation } from 'react-router-dom'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { AcmeContentBoundary } from '@/components/AcmeContentBoundary'
import { I18nProvider } from '@/lib/i18n'
import { SessionProvider } from '@/lib/session'
import { NetworkTopology } from './NetworkTopology'
import type { NetworkTopologyData } from './networkTopology/types'

const mockApi = vi.fn()
vi.mock('@/lib/api', async () => {
  const actual = await vi.importActual<typeof import('@/lib/api')>('@/lib/api')
  return {
    ...actual,
    loadSession: () => ({ baseUrl: 'http://127.0.0.1:9910', token: 'test-token' }),
    api: (...args: unknown[]) => mockApi(...args),
  }
})

const desktopFixture: NetworkTopologyData = {
  platform: {
    os: 'macos',
    arch: 'aarch64',
    openwrt: false,
    network_mode: 'local',
    ipv6_default_route: true,
  },
  runtime: {
    state: 'running',
    core: 'sing-box',
    core_version: '1.13.21',
    profile_name: 'Default',
    config_revision: 'abc123456789',
    config_source: 'runtime_config',
  },
  takeover: {
    mechanism: 'macos_system_dns',
    configured: true,
    component_ready: true,
    verified: null,
    summary: '系统 DNS 接管组件已就绪',
    detail: 'primary=127.0.0.1:20554',
  },
  original_system_dns: ['192.168.1.1', '8.8.8.8'],
  nodes: [
    {
      id: 'client.app',
      tier: 0,
      kind: 'client',
      title: '本机应用与浏览器',
      title_en: 'Local Apps',
      subtitle: 'macos (aarch64)',
      status: 'healthy',
      simple_visible: true,
      scenarios: ['all', 'cn', 'foreign'],
      metrics: [],
      rules_summary: ['本机请求起点'],
      debug_entry: 'system',
    },
    {
      id: 'system.resolver',
      tier: 1,
      kind: 'takeover',
      title: 'macOS 系统 DNS 接管',
      title_en: 'macOS System DNS',
      subtitle: '127.0.0.1:20554',
      status: 'healthy',
      simple_visible: true,
      scenarios: ['all', 'cn', 'foreign'],
      metrics: [],
      rules_summary: ['scutil 接管'],
      config_route: '/dns',
      debug_entry: 'system',
    },
    {
      id: 'sempre.frontend',
      tier: 2,
      kind: 'frontend',
      title: 'Sempre 前置 DNS',
      title_en: 'Sempre Frontend DNS',
      subtitle: '策略: rules-first',
      status: 'healthy',
      simple_visible: true,
      scenarios: ['all', 'cn', 'foreign'],
      metrics: [{ label: '国内域名规则', label_en: 'CN Rules', value: '68500' }],
      rules_summary: ['直连上游：223.5.5.5:53'],
      config_route: '/dns',
      debug_entry: 'sempre_frontend',
    },
    {
      id: 'core.dns',
      tier: 3,
      kind: 'core',
      title: 'sing-box DNS',
      title_en: 'Managed Core DNS',
      subtitle: '127.0.0.1:2053',
      status: 'healthy',
      simple_visible: true,
      scenarios: ['all', 'foreign'],
      metrics: [],
      rules_summary: ['FakeIP 合成'],
      config_route: '/subscriptions',
      debug_entry: 'core',
    },
    {
      id: 'upstream.tunnel',
      tier: 4,
      kind: 'upstream',
      title: '远程加密 DNS (经代理)',
      title_en: 'Remote Encrypted DNS',
      subtitle: 'https://1.1.1.1/dns-query',
      status: 'healthy',
      simple_visible: false,
      scenarios: ['all', 'foreign'],
      metrics: [],
      rules_summary: ['DoH 代理隧道'],
    },
  ],
  edges: [
    {
      id: 'e1',
      from: 'client.app',
      to: 'system.resolver',
      semantic: 'primary',
      active: true,
      simple_visible: true,
      label: '系统 DNS 请求',
      label_en: 'OS DNS query',
      scenarios: ['all', 'cn', 'foreign'],
      detail: '应用调用系统解析器',
    },
    {
      id: 'e2',
      from: 'system.resolver',
      to: 'sempre.frontend',
      semantic: 'primary',
      active: true,
      simple_visible: true,
      label: '本地接管转发',
      label_en: 'Intercepted DNS',
      scenarios: ['all', 'cn', 'foreign'],
      detail: '进入前置解析器',
    },
    {
      id: 'e3',
      from: 'sempre.frontend',
      to: 'core.dns',
      semantic: 'primary',
      active: true,
      simple_visible: true,
      label: '非国内转发',
      label_en: 'Foreign',
      scenarios: ['all', 'foreign'],
      detail: '进入核心',
    },
  ],
  issues: [],
}

function LocationProbe() {
  const loc = useLocation()
  return <div data-testid="loc">{`${loc.pathname}${loc.search}`}</div>
}

function renderTopology() {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={qc}>
      <I18nProvider>
        <SessionProvider>
          <AcmeContentBoundary>
            <MemoryRouter initialEntries={['/network-topology']}>
              <Routes>
                <Route path="/network-topology" element={<NetworkTopology />} />
                <Route path="/network-diagnostics" element={<LocationProbe />} />
              </Routes>
            </MemoryRouter>
          </AcmeContentBoundary>
        </SessionProvider>
      </I18nProvider>
    </QueryClientProvider>,
  )
}

describe('NetworkTopology page', () => {
  beforeEach(() => {
    localStorage.setItem('sempre.locale', 'zh-CN')
    mockApi.mockResolvedValue(desktopFixture)
  })
  afterEach(() => {
    cleanup()
    vi.clearAllMocks()
  })

  it('renders pre-takeover original DNS separately, toggles detailed view, and jumps to entry diagnostics', async () => {
    renderTopology()
    await waitFor(() => expect(screen.getAllByText('Sempre 前置 DNS').length).toBeGreaterThan(0))

    // Original pre-takeover DNS is rendered in the restore info block
    expect(screen.getByText('192.168.1.1')).toBeTruthy()
    expect(screen.getByText('8.8.8.8')).toBeTruthy()

    // Detailed-only node is hidden in simple view and shown in detailed view
    expect(screen.queryByText('远程加密 DNS (经代理)')).toBeNull()
    fireEvent.click(screen.getByText('详细视图'))
    expect(screen.getByText('远程加密 DNS (经代理)')).toBeTruthy()

    // Clicking "从这里调试" on the default-selected frontend node navigates with entry=sempre_frontend
    fireEvent.click(screen.getByText('从这里调试'))
    await waitFor(() =>
      expect(screen.getByTestId('loc').textContent).toBe(
        '/network-diagnostics?tab=dns&entry=sempre_frontend',
      ),
    )
  })
})
