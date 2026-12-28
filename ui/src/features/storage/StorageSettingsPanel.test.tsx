import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { AcmeContentBoundary } from '@/components/AcmeContentBoundary'
import { I18nProvider } from '@/lib/i18n'
import { SessionProvider } from '@/lib/session'
import type { TrafficPersistenceView } from '@/lib/traffic'
import { TrafficCoverageBanner } from '../traffic/TrafficCoverageBanner'
import { StorageSettingsPanel } from './StorageSettingsPanel'
import type { StorageApiResponse } from './types'

const mockApi = vi.fn()
vi.mock('@/lib/api', async () => {
  const actual = await vi.importActual<typeof import('@/lib/api')>('@/lib/api')
  return {
    ...actual,
    loadSession: () => ({ baseUrl: 'http://127.0.0.1:9910', token: 'test-token' }),
    api: (...args: unknown[]) => mockApi(...args),
  }
})

function renderWithProviders(element: React.ReactElement) {
  localStorage.setItem('sempre.locale', 'zh-CN')
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  })
  return render(
    <QueryClientProvider client={queryClient}>
      <I18nProvider>
        <SessionProvider>
          <AcmeContentBoundary>{element}</AcmeContentBoundary>
        </SessionProvider>
      </I18nProvider>
    </QueryClientProvider>,
  )
}

const storageFixture: StorageApiResponse = {
  openwrt: true,
  config: {
    schema: 1,
    data_dir: '/tmp/sempre/data',
    stats_save_interval_seconds: 86400,
    save_stats_on_shutdown: true,
    traffic_memory_max_bytes: 4 * 1024 * 1024,
    traffic_disk_max_bytes: 128 * 1024 * 1024,
    bound_store_id: null,
  },
  inspection: {
    data_dir: '/tmp/sempre/data',
    media_kind: 'tmpfs',
    filesystem: 'tmpfs',
    mount_point: '/tmp',
    available_bytes: 64 * 1024 * 1024,
    health: { state: 'ready' },
    store_id: null,
  },
  core_degraded: true,
  core_degraded_reason: 'external storage target /mnt/sda1/sempre is not mounted',
  effective_core_workdir: '/tmp/sempre/degraded-core-data/sing-box',
  effective_core_cache_path: '/etc/sing-box/remote-cache.db',
  core_cache_bytes: 65536,
  remote_cache_path_override: '/etc/sing-box/remote-cache.db',
  traffic_persistence: {
    media_kind: 'tmpfs',
    data_dir: '/tmp/sempre/data',
    ram_bytes: 12288,
    ram_max_bytes: 4 * 1024 * 1024,
    disk_bytes: 0,
    disk_max_bytes: 128 * 1024 * 1024,
    unsynced_bytes: 12288,
    save_interval_seconds: 86400,
    save_on_shutdown: true,
    last_saved_at: null,
    storage_error: null,
    missing_ranges: [],
  },
}

describe('StorageSettingsPanel and TrafficCoverageBanner', () => {
  beforeEach(() => {
    mockApi.mockReset()
  })

  afterEach(() => {
    cleanup()
  })

  it('renders OpenWrt storage settings, 6-category policy table, alerts, and submits save and flush', async () => {
    mockApi.mockImplementation((_session: unknown, path: string, init?: RequestInit) => {
      if (path === '/storage' && (!init || !init.method || init.method === 'GET')) {
        return Promise.resolve(storageFixture)
      }
      if (path === '/storage' && init?.method === 'PUT') {
        const body = JSON.parse(String(init.body))
        return Promise.resolve({
          ...storageFixture,
          config: { ...storageFixture.config, data_dir: body.data_dir },
        })
      }
      if (path === '/storage/flush' && init?.method === 'POST') {
        return Promise.resolve({ ...storageFixture, flushed: true })
      }
      return Promise.reject(new Error(`unexpected ${path}`))
    })

    renderWithProviders(<StorageSettingsPanel />)

    await waitFor(() => {
      expect(screen.getByText('统计数据保存间隔')).toBeTruthy()
    })
    expect(screen.getByText('各类数据存储位置与写入策略说明')).toBeTruthy()
    expect(screen.getByText('核心与系统配置')).toBeTruthy()
    expect(screen.getByText('核心运行态与锁')).toBeTruthy()
    expect(screen.getByText('订阅与在线规则集缓存')).toBeTruthy()
    expect(screen.getByText('流量历史统计')).toBeTruthy()
    expect(screen.getByText('sing-box cache.db（节点/FakeIP）')).toBeTruthy()
    expect(screen.getByText('核心面板静态资源 (ui)')).toBeTruthy()
    expect(screen.getByText(/sing-box 当前运行在内存隔离降级目录/)).toBeTruthy()
    expect(screen.getByText(/当前远端订阅显式指定了绝对路径 cache_file.path/)).toBeTruthy()

    fireEvent.click(screen.getByText('/mnt/sda1/sempre'))
    fireEvent.click(screen.getByText('保存存储配置'))
    await waitFor(() => {
      expect(mockApi).toHaveBeenCalledWith(
        expect.anything(),
        '/storage',
        expect.objectContaining({
          method: 'PUT',
          body: expect.stringContaining('/mnt/sda1/sempre'),
        }),
      )
    })

    fireEvent.click(screen.getByText('立即保存统计数据'))
    await waitFor(() => {
      expect(mockApi).toHaveBeenCalledWith(
        expect.anything(),
        '/storage/flush',
        expect.objectContaining({ method: 'POST' }),
      )
    })
  })

  it('distinguishes storage failure, unsynced memory drop, and genuine zero traffic', () => {
    const basePersistence: TrafficPersistenceView = {
      media_kind: 'external_disk',
      data_dir: '/mnt/sda1/sempre',
      ram_bytes: 0,
      ram_max_bytes: 4 * 1024 * 1024,
      disk_bytes: 0,
      disk_max_bytes: 128 * 1024 * 1024,
      unsynced_bytes: 0,
      save_interval_seconds: 86400,
      save_on_shutdown: true,
      last_saved_at: null,
      storage_error: 'external storage target /mnt/sda1/sempre is not mounted',
      missing_ranges: [],
    }

    const { rerender } = renderWithProviders(
      <TrafficCoverageBanner persistence={basePersistence} isEmptyTotals />,
    )
    expect(screen.getByText('持久化存储不可用，已暂停向目标磁盘写入')).toBeTruthy()

    rerender(
      <QueryClientProvider client={new QueryClient()}>
        <I18nProvider>
          <SessionProvider>
            <AcmeContentBoundary>
              <TrafficCoverageBanner
                persistence={{
                  ...basePersistence,
                  storage_error: null,
                  missing_ranges: [
                    { from: 1_700_000_000_000, until: 1_700_003_600_000, reason: 'memory_ceiling_unsynced' },
                  ],
                }}
                isEmptyTotals={false}
              />
            </AcmeContentBoundary>
          </SessionProvider>
        </I18nProvider>
      </QueryClientProvider>,
    )
    expect(screen.getByText('部分历史区间因达到内存缓存上限已丢弃未落盘明细')).toBeTruthy()

    rerender(
      <QueryClientProvider client={new QueryClient()}>
        <I18nProvider>
          <SessionProvider>
            <AcmeContentBoundary>
              <TrafficCoverageBanner
                persistence={{ ...basePersistence, media_kind: 'tmpfs', storage_error: null, missing_ranges: [] }}
                isEmptyTotals
              />
            </AcmeContentBoundary>
          </SessionProvider>
        </I18nProvider>
      </QueryClientProvider>,
    )
    expect(screen.queryByText('持久化存储不可用，已暂停向目标磁盘写入')).toBeNull()
    expect(screen.queryByText('部分历史区间因达到内存缓存上限已丢弃未落盘明细')).toBeNull()
    expect(screen.getByText(/当前所选时段无流量记录/)).toBeTruthy()

    rerender(
      <QueryClientProvider client={new QueryClient()}>
        <I18nProvider>
          <SessionProvider>
            <AcmeContentBoundary>
              <TrafficCoverageBanner
                persistence={{
                  ...basePersistence,
                  storage_error: null,
                  disk_busy_partial: true,
                  missing_ranges: [],
                }}
                isEmptyTotals={false}
              />
            </AcmeContentBoundary>
          </SessionProvider>
        </I18nProvider>
      </QueryClientProvider>,
    )
    expect(screen.getByText(/存储设备正在同步或响应繁忙/)).toBeTruthy()
  })
})
