import { useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { KeyRound, Play, Radar, Square } from 'lucide-react'
import { Alert, Button, Checkbox, Input, Modal, Password, Select, Tag, useToast } from '@acme/components'
import type { CaptureSnapshot } from '../../../features/capture/types'
import { api } from '../../../lib/api'
import type { Session } from '../../../lib/types'
import { DnsFindingsPanel } from './DnsFindingsAndCompare'
import { DnsTraceTree, ProvenanceLegend } from './DnsTraceTree'
import { useLiveClientDnsTrace } from './useDnsTrace'

export function DnsLiveCaptureView({ session, zh }: { session: Session | null; zh: boolean }) {
  const toast = useToast()
  const queryClient = useQueryClient()
  const capture = useQuery({
    queryKey: ['capture'],
    queryFn: () => api<CaptureSnapshot>(session!, '/capture'),
    enabled: Boolean(session),
  })
  const live = useLiveClientDnsTrace(session, zh)

  const [clientIp, setClientIp] = useState<string>('')
  const [domainFilter, setDomainFilter] = useState<string>('')
  const [durationSecs, setDurationSecs] = useState<number>(30)
  const [captureDnsmasqLog, setCaptureDnsmasqLog] = useState<boolean>(false)

  const [authOpen, setAuthOpen] = useState(false)
  const [authUser, setAuthUser] = useState('admin')
  const [authPass, setAuthPass] = useState('')
  const [authSaving, setAuthSaving] = useState(false)

  const devices = capture.data?.lan_devices ?? []
  const adgSys = capture.data?.adguard_system
  const needsAdgAuth = Boolean(adgSys?.initialized && adgSys.usernames.length > 0 && !adgSys.api_connected)

  const clientOptions = [
    { value: '', label: zh ? '全部局域网设备' : 'All LAN devices' },
    ...devices.map((d) => ({
      value: d.ip,
      label: d.hostname ? `${d.hostname} · ${d.ip}` : `${d.ip} (${d.mac})`,
    })),
  ]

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
          type="warning"
          showIcon
          message={zh ? '尚未绑定 AdGuard Home 查询日志凭据' : 'AdGuard Home QueryLog credentials not linked'}
          description={
            <div className="mt-1 flex flex-wrap items-center justify-between gap-2 text-xs">
              <span>
                {zh
                  ? '实时客户端追踪依赖读取 AdGuard Home QueryLog API 来定位哪台局域网设备发起了什么域名请求。请在下方一键绑定现有密码（或在「透明接管」页面重置 ADG 密码自动绑定）。'
                  : 'Live client capture reads AdGuard Home QueryLog API to attribute queries per LAN IP. Bind your existing ADG password here.'}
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

      <div className="grid gap-3 sm:grid-cols-3">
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
        <label className="block">
          <span className="mb-1.5 block text-xs font-medium">{zh ? '域名过滤（可选）' : 'Domain filter (optional)'}</span>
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
        <Checkbox
          checked={captureDnsmasqLog}
          disabled={live.run?.running}
          onChange={(e) => setCaptureDnsmasqLog(e.target.checked)}
        >
          <span className="text-xs text-[var(--muted)]">
            {zh
              ? '深度模式：捕获期间临时开启 dnsmasq 查询日志（结束后自动关闭并恢复）'
              : 'Temporarily enable dnsmasq query logs during capture (auto-restored)'}
          </span>
        </Checkbox>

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
                clientIp,
                domainFilter,
                durationSecs,
                captureDnsmasqLog,
              })
            }
          >
            {zh ? '开始实时捕获' : 'Start live capture'}
          </Button>
        )}
      </div>

      <ProvenanceLegend zh={zh} />

      {live.run ? (
        <div className="space-y-4 border-t border-[var(--border)] pt-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2 text-xs">
              <Tag color={live.run.running ? 'processing' : 'default'}>
                {live.run.running ? (zh ? '正在监听真实客户端 DNS 请求…' : 'Listening for live client DNS queries…') : (zh ? '捕获已结束' : 'Capture finished')}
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
                  ? (zh ? '现在请在手机或电脑上打开目标网页，真实 DNS 链路将实时出现在这里…' : 'Open the target site on your phone or PC now; live DNS traces will appear here…')
                  : (zh ? '捕获窗口内未观察到匹配的客户端 DNS 请求（若客户端开启了浏览器安全 DNS / DoH，请留意上方加密旁路提示）。' : 'No matching port-53 DNS queries observed during the window.')}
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
              ? '凭据将以 0600 权限加密保存在路由器本地 /etc/sempre/adguard-auth.json，仅用于本机读取 /control/querylog 关联 DNS 调试日志。'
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
