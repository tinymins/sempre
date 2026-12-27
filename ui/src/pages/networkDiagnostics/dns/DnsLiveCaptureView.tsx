import { useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { KeyRound, Play, Radar, ShieldCheck, Square } from 'lucide-react'
import {
  Alert,
  Button,
  Checkbox,
  Input,
  Modal,
  Password,
  Select,
  Tag,
  useToast,
} from '@acme/components'
import type { CaptureSnapshot } from '../../../features/capture/types'
import { api } from '../../../lib/api'
import type { Session } from '../../../lib/types'
import { DnsFindingsPanel } from './DnsFindingsAndCompare'
import { DnsTraceTree, ProvenanceLegend } from './DnsTraceTree'
import { useLiveClientDnsTrace } from './useDnsTrace'

interface TakeoverVerifyResult {
  verified: boolean
  canary: string
  elapsed_ms: number
  detail: string
}

export function DnsLiveCaptureView({
  session,
  zh,
  openwrt,
}: {
  session: Session | null
  zh: boolean
  openwrt: boolean
}) {
  const toast = useToast()
  const queryClient = useQueryClient()
  const capture = useQuery({
    queryKey: ['capture'],
    queryFn: () => api<CaptureSnapshot>(session!, '/capture'),
    enabled: Boolean(session) && openwrt,
  })
  const live = useLiveClientDnsTrace(session, zh)

  const [clientIp, setClientIp] = useState<string>('')
  const [domainFilter, setDomainFilter] = useState<string>('')
  const [durationSecs, setDurationSecs] = useState<number>(30)
  const [captureDnsmasqLog, setCaptureDnsmasqLog] = useState<boolean>(false)

  const [verifying, setVerifying] = useState(false)
  const [verifyResult, setVerifyResult] = useState<TakeoverVerifyResult | null>(null)

  const [authOpen, setAuthOpen] = useState(false)
  const [authUser, setAuthUser] = useState('admin')
  const [authPass, setAuthPass] = useState('')
  const [authSaving, setAuthSaving] = useState(false)

  const devices = capture.data?.lan_devices ?? []
  const adgSys = capture.data?.adguard_system
  const needsAdgAuth =
    openwrt && Boolean(adgSys?.initialized && adgSys.usernames.length > 0 && !adgSys.api_connected)

  const clientOptions = [
    { value: '', label: zh ? '全部局域网设备' : 'All LAN devices' },
    ...devices.map((d) => ({
      value: d.ip,
      label: d.hostname ? `${d.hostname} · ${d.ip}` : `${d.ip} (${d.mac})`,
    })),
  ]

  const runVerifyTakeover = async () => {
    if (!session || verifying) return
    setVerifying(true)
    try {
      const res = await api<TakeoverVerifyResult>(session, '/network/diagnostics/dns/verify-takeover', {
        method: 'POST',
        body: '{}',
      })
      setVerifyResult(res)
      await queryClient.invalidateQueries({ queryKey: ['network', 'topology'] })
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err))
    } finally {
      setVerifying(false)
    }
  }

  const bindAdgAuth = async () => {
    if (!session || !authPass) return
    setAuthSaving(true)
    try {
      await api(session, '/adguard/auth', {
        method: 'POST',
        body: JSON.stringify({ username: authUser.trim() || 'admin', password: authPass }),
      })
      await queryClient.invalidateQueries({ queryKey: ['capture'] })
      setAuthOpen(false)
      setAuthPass('')
      toast.success(zh ? '已绑定 AdGuard Home QueryLog API 凭据！' : 'Connected AdGuard Home QueryLog API!')
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err))
    } finally {
      setAuthSaving(false)
    }
  }

  return (
    <div className="space-y-4">
      {needsAdgAuth ? (
        <Alert
          type="info"
          showIcon
          message={
            zh
              ? '尚未绑定 AdGuard Home 凭据（当前自动降级使用 sing-box 实时日志流捕获）'
              : 'AdGuard Home credentials unlinked (using sing-box live debug log fallback)'
          }
          description={
            <div className="mt-1 flex flex-wrap items-center justify-between gap-2 text-xs">
              <span>
                {zh
                  ? '绑定 AdGuard Home 密码后可额外展示广告过滤清单与上游耗时；未绑定时仍可直接通过 sing-box DNS 入站日志捕获请求。'
                  : 'Bind your ADG password to include AdGuard filter rule hits; without it, live capture still streams from sing-box DNS logs.'}
              </span>
              <Button
                size="small"
                icon={<KeyRound size={13} />}
                onClick={() => {
                  setAuthUser(adgSys?.usernames[0] || 'admin')
                  setAuthOpen(true)
                }}
              >
                {zh ? '绑定 ADG 密码' : 'Connect ADG API'}
              </Button>
            </div>
          }
        />
      ) : null}

      {verifyResult ? (
        <Alert
          type={verifyResult.verified ? 'success' : 'warning'}
          showIcon
          message={
            verifyResult.verified
              ? (zh ? '系统 DNS 接管实测已证实' : 'OS DNS Takeover Verified')
              : (zh ? '系统 DNS 接管实测未命中' : 'OS DNS Takeover Check Failed')
          }
          description={verifyResult.detail}
        />
      ) : null}

      <div className={`grid gap-3 ${openwrt ? 'sm:grid-cols-3' : 'sm:grid-cols-2'}`}>
        {openwrt ? (
          <label className="block">
            <span className="mb-1.5 block text-xs font-medium">{zh ? '追踪客户端' : 'LAN Client'}</span>
            <Select
              className="w-full"
              value={clientIp}
              options={clientOptions}
              disabled={live.run?.running}
              onChange={(val) => setClientIp(String(val ?? ''))}
            />
          </label>
        ) : null}
        <label className="block">
          <span className="mb-1.5 block text-xs font-medium">
            {zh ? '域名过滤（可选）' : 'Domain filter (optional)'}
          </span>
          <Input
            value={domainFilter}
            disabled={live.run?.running}
            placeholder="google.com"
            onChange={(e) => setDomainFilter(e.target.value)}
          />
        </label>
        <label className="block">
          <span className="mb-1.5 block text-xs font-medium">{zh ? '捕获时长' : 'Capture window'}</span>
          <Select
            className="w-full"
            value={durationSecs}
            disabled={live.run?.running}
            options={[
              { value: 15, label: zh ? '15 秒' : '15 seconds' },
              { value: 30, label: zh ? '30 秒' : '30 seconds' },
              { value: 60, label: zh ? '60 秒' : '60 seconds' },
            ]}
            onChange={(val) => setDurationSecs(Number(val ?? 30))}
          />
        </label>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-3">
        {openwrt ? (
          <Checkbox
            checked={captureDnsmasqLog}
            disabled={live.run?.running}
            onChange={(e) => setCaptureDnsmasqLog(e.target.checked)}
          >
            <span className="text-xs text-[var(--muted)]">
              {zh
                ? '深度模式：捕获期间仅在内存中临时开启 dnsmasq 查询日志（零 UCI 改动，结束自动恢复）'
                : 'Temporarily enable RAM-only dnsmasq query logs during capture (zero UCI edit)'}
            </span>
          </Checkbox>
        ) : (
          <span className="text-xs text-[var(--muted)]">
            {zh
              ? '按需挂载 Sempre 前置 DNS 内存广播流与核心实时日志，不落盘，不污染持久查询历史。'
              : 'Subscribes on-demand to Sempre Frontend DNS & core debug logs with zero disk overhead.'}
          </span>
        )}

        <div className="flex flex-wrap items-center gap-2">
          <Button
            icon={<ShieldCheck size={14} />}
            loading={verifying}
            disabled={live.run?.running}
            onClick={() => void runVerifyTakeover()}
          >
            {zh ? '验证系统 DNS 接管' : 'Verify DNS Takeover'}
          </Button>
          {live.run?.running ? (
            <Button variant="primary" icon={<Square size={14} />} onClick={live.stop}>
              {zh ? '停止捕获' : 'Stop capture'}
            </Button>
          ) : (
            <Button
              variant="primary"
              icon={<Play size={14} />}
              onClick={() =>
                live.start({
                  clientIp: openwrt ? clientIp : '',
                  domainFilter,
                  durationSecs,
                  captureDnsmasqLog: openwrt && captureDnsmasqLog,
                })
              }
            >
              {zh ? '开始实时捕获' : 'Start live capture'}
            </Button>
          )}
        </div>
      </div>

      <ProvenanceLegend zh={zh} />

      {live.run ? (
        <div className="space-y-4 border-t border-[var(--border)] pt-4">
          <div className="flex flex-wrap items-center gap-2 text-xs">
            <Tag color={live.run.running ? 'processing' : 'default'}>
              {live.run.running
                ? (zh ? '正在监听实时 DNS 请求…' : 'Listening for live DNS queries…')
                : (zh ? '捕获已结束' : 'Capture finished')}
            </Tag>
            <span className="text-[var(--muted)]">
              {zh ? `已捕获 ${live.run.queries.length} 次 DNS 查询` : `${live.run.queries.length} queries captured`}
            </span>
            {live.run.nftPacketsDelta !== undefined && live.run.nftPacketsDelta !== null ? (
              <Tag color="success">
                {zh ? `nftables 重定向报文 +${live.run.nftPacketsDelta}` : `nftables redirected +${live.run.nftPacketsDelta} pkts`}
              </Tag>
            ) : null}
          </div>

          {live.run.error ? <Alert type="error" showIcon message={live.run.error} /> : null}
          <DnsFindingsPanel findings={live.run.findings} zh={zh} />

          {live.run.queries.length ? (
            <DnsTraceTree queries={live.run.queries} zh={zh} />
          ) : (
            <div className="flex min-h-[120px] flex-col items-center justify-center gap-1.5 rounded-lg border border-dashed border-[var(--border)] p-6 text-center text-xs text-[var(--muted)]">
              <Radar size={22} />
              <span>
                {live.run.running
                  ? (openwrt
                      ? (zh ? '现在请在手机或电脑上打开目标网页，真实 DNS 链路将实时出现在这里…' : 'Open the target site on your phone or PC now…')
                      : (zh ? '现在请在本机浏览器或应用中访问目标域名，前置规则与核心链路将实时出现…' : 'Browse or run an app on this machine now; live DNS traces will appear here…'))
                  : (zh ? '捕获窗口内未观察到匹配的 DNS 请求（若浏览器开启了安全 DNS / DoH，请留意上方加密旁路告警）。' : 'No matching DNS queries observed during the capture window.')}
              </span>
            </div>
          )}
        </div>
      ) : null}

      <Modal
        open={authOpen}
        title={zh ? '绑定现有 AdGuard Home 登录凭据' : 'Connect AdGuard Home API Credentials'}
        okText={zh ? '校验并保存' : 'Verify & Save'}
        cancelText={zh ? '取消' : 'Cancel'}
        confirmLoading={authSaving}
        onCancel={() => setAuthOpen(false)}
        onOk={() => {
          void bindAdgAuth()
          return undefined
        }}
      >
        <div className="space-y-3 py-1 text-xs">
          <p className="text-[var(--muted)]">
            {zh
              ? '凭据将以 0600 权限保存在路由器本地 /etc/sempre/adguard-auth.json，仅用于本机读取 /control/querylog 关联 DNS 调试日志。'
              : 'Stored locally at /etc/sempre/adguard-auth.json (0600) solely for local /control/querylog DNS trace correlation.'}
          </p>
          <label className="block">
            <span className="mb-1 block font-medium">{zh ? '用户名' : 'Username'}</span>
            <Input value={authUser} onChange={(e) => setAuthUser(e.target.value)} />
          </label>
          <label className="block">
            <span className="mb-1 block font-medium">{zh ? '密码' : 'Password'}</span>
            <Password value={authPass} onChange={(e) => setAuthPass(e.target.value)} />
          </label>
        </div>
      </Modal>
    </div>
  )
}
