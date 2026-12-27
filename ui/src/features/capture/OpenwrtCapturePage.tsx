import { useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { DatabaseZap, Laptop, Plus, RefreshCw, Save, Shield, Trash2, Zap } from 'lucide-react'
import { Alert, CodeBlock, InputNumber, SegmentedToggle, Select, Switch, Tag, useToast } from '@acme/components'
import { Badge, Button, Card, Field, Input, PageTitle, Spinner } from '../../components/ui'
import { api } from '../../lib/api'
import { useI18n } from '../../lib/i18n'
import { useSession } from '../../lib/session'
import type { CaptureDnsTopologyIssue, CaptureSettings, CaptureSnapshot } from './types'

export function OpenwrtCapturePage() {
  const { locale } = useI18n()
  const zh = locale === 'zh-CN'
  const toast = useToast()
  const { session } = useSession()
  const queryClient = useQueryClient()
  const query = useQuery({
    queryKey: ['capture'],
    queryFn: () => api<CaptureSnapshot>(session!, '/capture'),
    enabled: Boolean(session),
    refetchInterval: 5000,
  })
  const [edited, setEdited] = useState<CaptureSettings | null>(null)
  const [macInput, setMacInput] = useState('')
  const [selectedDeviceMac, setSelectedDeviceMac] = useState<string>('')
  const draft = edited ?? query.data?.settings ?? null
  const dirty = edited !== null

  const patchDraft = (patch: Partial<CaptureSettings>) => {
    setEdited((current) => {
      const base = current ?? query.data?.settings
      return base ? { ...base, ...patch } : null
    })
  }

  const save = useMutation({
    mutationFn: (next: CaptureSettings) =>
      api<CaptureSnapshot>(session!, '/capture', { method: 'PUT', body: JSON.stringify(next) }),
    onSuccess: (snapshot) => {
      queryClient.setQueryData(['capture'], snapshot)
      setEdited(null)
      toast.success(zh ? '已保存并热更新网关接管规则。' : 'Saved and hot-applied gateway capture rules.')
    },
    onError: (error: Error) => toast.error(error.message),
  })

  const refreshGeoip = useMutation({
    mutationFn: () => api<CaptureSnapshot>(session!, '/capture/geoip/refresh', { method: 'POST' }),
    onSuccess: (snapshot) => {
      queryClient.setQueryData(['capture'], snapshot)
      toast.success(zh ? '国内 IP 列表已更新并应用。' : 'Domestic GeoIP list updated and applied.')
    },
    onError: (error: Error) => toast.error(error.message),
  })

  const devicesByMac = useMemo(() => {
    const map = new Map<string, { ip: string; hostname: string }>()
    for (const item of query.data?.lan_devices ?? []) {
      map.set(item.mac.toLowerCase(), { ip: item.ip, hostname: item.hostname })
    }
    return map
  }, [query.data?.lan_devices])

  if (query.isLoading || !draft || !query.data) {
    return <div className="grid min-h-64 place-items-center"><Spinner /></div>
  }

  const { status, interfaces, lan_devices, dns_topology } = query.data
  const frontEnabled = draft.front_dns_port !== null
  const suggestedFrontPort = dns_topology.adguard.port && dns_topology.adguard.port !== 53
    ? dns_topology.adguard.port
    : 5553
  const dnsmasqPort = dns_topology.dnsmasq.port || 53
  const recommendedAdgUpstreams = `127.0.0.1:${dns_topology.core_dns_port}\n[/lan/local/in-addr.arpa/ip6.arpa/]127.0.0.1:${dnsmasqPort}`
  const interfaceOptions = interfaces.map((name) => ({ value: name, label: name }))
  const availableDevices = lan_devices.filter((item) => !draft.bypass_macs.includes(item.mac.toLowerCase()))

  const addMac = (raw: string) => {
    const mac = raw.trim().toLowerCase()
    if (!mac) return
    if (!/^([0-9a-f]{2}:){5}[0-9a-f]{2}$/.test(mac)) {
      toast.error(zh ? 'MAC 地址格式需为 aa:bb:cc:dd:ee:ff' : 'MAC format must be aa:bb:cc:dd:ee:ff')
      return
    }
    if (!draft.bypass_macs.includes(mac)) {
      patchDraft({ bypass_macs: [...draft.bypass_macs, mac] })
    }
    setMacInput('')
    setSelectedDeviceMac('')
  }

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <PageTitle title={zh ? '透明网关接管' : 'Gateway Capture'} />
        <div className="flex items-center gap-2">
          {dirty ? <Badge tone="warning">{zh ? '有未保存更改' : 'Unsaved changes'}</Badge> : null}
          <Button variant="primary" disabled={!dirty || save.isPending} onClick={() => save.mutate(draft)}>
            {save.isPending ? <Spinner /> : <Save size={16} />}
            {zh ? '保存并应用规则' : 'Save & apply'}
          </Button>
        </div>
      </div>

      <Card className="p-4 md:p-5">
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div className="flex items-center gap-3">
            <span className="grid size-9 place-items-center rounded-md bg-emerald-500/10 text-emerald-600"><Shield size={18} /></span>
            <div>
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="text-sm font-semibold">{zh ? 'LAN 透明代理与 DNS 劫持' : 'LAN TProxy & DNS Redirection'}</h2>
                <Badge tone={status.active ? 'success' : 'warning'}>{status.active ? (zh ? '规则已加载' : 'Active') : (zh ? '未激活' : 'Inactive')}</Badge>
              </div>
              <p className="mt-1 text-xs text-[var(--muted)]">
                {status.active
                  ? (zh
                    ? `TProxy :${status.tproxy_port} · DNS 重定向 :${status.dns_port} · 接口 ${(status.lan_interfaces ?? []).join(', ')} · 国内直连 ${status.cn_prefixes ?? 0} 段`
                    : `TProxy :${status.tproxy_port} · DNS :${status.dns_port} · Interfaces ${(status.lan_interfaces ?? []).join(', ')} · CN ${status.cn_prefixes ?? 0} CIDRs`)
                  : (zh ? '规则独立于 sing-box 进程驻留，核心重启与防火墙重载期间不漏流量。' : 'Capture rules outlive core restarts and restore automatically across fw4 reloads.')}
              </p>
            </div>
          </div>
          <Switch aria-label={zh ? '启用网关接管' : 'Enable gateway capture'} checked={draft.enabled} onChange={(enabled) => patchDraft({ enabled })} />
        </div>
        {status.dns_fallback ? (
          <div className="mt-4">
            <Alert
              type="warning"
              showIcon
              message={zh
                ? `前置 DNS 端口 :${status.configured_dns_port} 当前未监听，已自动旁路回退至 sing-box 核心 DNS (:${status.dns_port}) 保持全网畅通；前置服务恢复监听后将自动切回。`
                : `Front DNS port :${status.configured_dns_port} is not listening. Automatically fell back to sing-box DNS (:${status.dns_port}) and will switch back once the listener recovers.`}
            />
          </div>
        ) : null}
      </Card>

      <Card className="space-y-4 p-4 md:p-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <span className="text-cyan-600"><DatabaseZap size={18} /></span>
            <h2 className="text-sm font-semibold">{zh ? '前置 DNS 与 AdGuard Home 联动' : 'Front DNS & AdGuard Home Integration'}</h2>
          </div>
          <SegmentedToggle
            className="w-80"
            value={frontEnabled}
            checkedLabel={zh ? '前置 AdGuard Home' : 'Front AdGuard Home'}
            uncheckedLabel={zh ? `直连核心 DNS (:${dns_topology.core_dns_port})` : `Core DNS (:${dns_topology.core_dns_port})`}
            onChange={(enabled) => patchDraft({ front_dns_port: enabled ? (draft.front_dns_port ?? suggestedFrontPort) : null })}
          />
        </div>

        <p className="text-xs leading-5 text-[var(--muted)]">
          {frontEnabled
            ? (zh
              ? `标准串联链路：LAN 设备 (:53) → 前置 ADG (:${draft.front_dns_port}) 去广告并记录真实客户端 IP → sing-box (:${dns_topology.core_dns_port}) 国内外分流与 FakeIP → dnsmasq (:${dnsmasqPort}) 解析国内与局域网主机。`
              : `Chain: LAN (:53) → Front ADG (:${draft.front_dns_port}) → sing-box (:${dns_topology.core_dns_port}) → dnsmasq (:${dnsmasqPort}).`)
            : (zh
              ? `直连模式：LAN 设备 (:53) → sing-box (:${dns_topology.core_dns_port}) FakeIP 与国内外分流 → dnsmasq (:${dnsmasqPort})。`
              : `Direct mode: LAN (:53) → sing-box (:${dns_topology.core_dns_port}) → dnsmasq (:${dnsmasqPort}).`)}
        </p>

        {frontEnabled ? (
          <div className="grid gap-4 md:grid-cols-2">
            <Field label={zh ? '前置 DNS 监听端口' : 'Front DNS listen port'}>
              <div className="flex gap-2">
                <InputNumber
                  className="w-full"
                  min={1}
                  max={65535}
                  value={draft.front_dns_port ?? suggestedFrontPort}
                  onChange={(port) => patchDraft({ front_dns_port: typeof port === 'number' ? port : suggestedFrontPort })}
                />
                {dns_topology.adguard.port && draft.front_dns_port !== dns_topology.adguard.port ? (
                  <Button onClick={() => patchDraft({ front_dns_port: dns_topology.adguard.port! })}>
                    {zh ? `使用 ADG :${dns_topology.adguard.port}` : `Use ADG :${dns_topology.adguard.port}`}
                  </Button>
                ) : null}
              </div>
            </Field>
          </div>
        ) : null}

        <div className="grid gap-3 rounded-lg border border-[var(--border)] bg-[var(--surface-hover)] p-3 text-xs md:grid-cols-2">
          <div className="space-y-1">
            <div className="flex items-center gap-2 font-semibold">
              <span>dnsmasq</span>
              <Badge tone={dns_topology.dnsmasq.loop_detected ? 'danger' : dns_topology.dnsmasq.listening ? 'success' : 'warning'}>
                {`:${dns_topology.dnsmasq.port} · ${dns_topology.dnsmasq.listening ? (zh ? '监听中' : 'Listening') : (zh ? '未检测到监听' : 'Not listening')}`}
              </Badge>
            </div>
            <p className="text-[var(--muted)]">
              {dns_topology.dnsmasq.port !== 53 && dns_topology.dnsmasq.port !== 0
                ? (zh ? `检测到非 53 端口，Sempre 启动核心时会自动将本地回环 DNS 对齐至 127.0.0.1:${dns_topology.dnsmasq.port}。` : `Non-53 port detected; Sempre automatically aligns loopback local DNS to 127.0.0.1:${dns_topology.dnsmasq.port}.`)
                : (zh ? '负责 DHCP 局域网主机名与纯直连运营商 DNS 解析。' : 'Handles DHCP hostnames and direct ISP DNS resolution.')}
            </p>
          </div>
          <div className="space-y-1">
            <div className="flex items-center gap-2 font-semibold">
              <span>AdGuard Home</span>
              <Badge tone={!dns_topology.adguard.detected ? 'neutral' : dns_topology.adguard.listening ? 'success' : 'warning'}>
                {!dns_topology.adguard.detected
                  ? (zh ? '未检出本地配置文件' : 'Not detected')
                  : `:${dns_topology.adguard.port ?? '?'} · ${dns_topology.adguard.listening ? (zh ? '监听中' : 'Listening') : (zh ? '未启动' : 'Stopped')}`}
              </Badge>
            </div>
            <p className="truncate text-[var(--muted)]">
              {dns_topology.adguard.detected
                ? `${dns_topology.adguard.config_path} · ${dns_topology.adguard.points_to_core ? (zh ? `上游已接核心 :${dns_topology.core_dns_port}` : `Upstream -> :${dns_topology.core_dns_port}`) : (zh ? `上游未指向 127.0.0.1:${dns_topology.core_dns_port}` : `Upstream missing 127.0.0.1:${dns_topology.core_dns_port}`)}`
                : (zh ? '若使用自定义路径或其它前置解析器，直接填写上方端口即可。' : 'Specify any custom front DNS port above if installed elsewhere.')}
            </p>
          </div>
        </div>

        {dns_topology.issues.map((issue) => (
          <Alert key={issue.code} type={issue.severity === 'error' ? 'error' : 'warning'} showIcon message={issueMessage(issue, dns_topology.core_dns_port, draft.front_dns_port, zh)} />
        ))}

        {frontEnabled ? (
          <div className="space-y-2">
            <p className="text-xs font-medium">{zh ? 'AdGuard Home 极简推荐上游（无需再维护国内域名分流大列表；请同时在 ADG 关闭“乐观缓存”）：' : 'Recommended minimal AdGuard Home upstream_dns (disable optimistic caching in ADG):'}</p>
            <CodeBlock value={recommendedAdgUpstreams} language="text" />
          </div>
        ) : null}
      </Card>

      <Card className="space-y-4 p-4 md:p-5">
        <div className="flex items-center gap-2">
          <span className="text-emerald-600"><Laptop size={18} /></span>
          <div>
            <h2 className="text-sm font-semibold">{zh ? '设备直连绕过名单（MAC 白名单）' : 'Bypassed LAN Devices (MAC Bypass)'}</h2>
            <p className="mt-0.5 text-xs text-[var(--muted)]">{zh ? '名单内设备的流量与 DNS 均直接走路由器原生直连，不经过透明代理和 DNS 重定向。' : 'Listed MAC addresses bypass both transparent TProxy and DNS redirection.'}</p>
          </div>
        </div>
        <div className="grid gap-3 md:grid-cols-2">
          <Field label={zh ? '从在线局域网设备选择' : 'Pick discovered LAN device'}>
            <div className="flex gap-2">
              <Select
                className="w-full"
                value={selectedDeviceMac || undefined}
                placeholder={zh ? '选择 DHCP / ARP 设备…' : 'Select DHCP / ARP device…'}
                options={availableDevices.map((item) => ({
                  value: item.mac,
                  label: `${item.hostname ? `${item.hostname} · ` : ''}${item.ip} (${item.mac})`,
                }))}
                onChange={(val) => setSelectedDeviceMac(String(val ?? ''))}
              />
              <Button disabled={!selectedDeviceMac} onClick={() => addMac(selectedDeviceMac)}><Plus size={16} />{zh ? '添加' : 'Add'}</Button>
            </div>
          </Field>
          <Field label={zh ? '手动输入 MAC 地址' : 'Enter MAC manually'}>
            <div className="flex gap-2">
              <Input value={macInput} placeholder="aa:bb:cc:dd:ee:ff" onChange={(e) => setMacInput(e.target.value)} />
              <Button disabled={!macInput.trim()} onClick={() => addMac(macInput)}><Plus size={16} />{zh ? '添加' : 'Add'}</Button>
            </div>
          </Field>
        </div>
        {draft.bypass_macs.length > 0 ? (
          <div className="flex flex-wrap gap-2 pt-1">
            {draft.bypass_macs.map((mac) => {
              const info = devicesByMac.get(mac.toLowerCase())
              return (
                <Tag key={mac} className="flex items-center gap-1.5 py-1 font-mono text-xs">
                  <span>{info ? `${info.hostname ? `${info.hostname} · ` : ''}${info.ip} (${mac})` : mac}</span>
                  <Button
                    size="small"
                    variant="ghost"
                    title={zh ? '移除' : 'Remove'}
                    aria-label={`${zh ? '移除' : 'Remove'} ${mac}`}
                    onClick={() => patchDraft({ bypass_macs: draft.bypass_macs.filter((item) => item !== mac) })}
                  >
                    <Trash2 size={12} />
                  </Button>
                </Tag>
              )
            })}
          </div>
        ) : (
          <p className="text-xs text-[var(--muted)]">{zh ? '当前无绕过设备，局域网全部设备受透明代理保护。' : 'No bypassed MACs configured.'}</p>
        )}
      </Card>

      <Card className="space-y-4 p-4 md:p-5">
        <div className="flex items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <span className="text-amber-600"><Zap size={18} /></span>
            <div>
              <h2 className="text-sm font-semibold">{zh ? '接口、选择性软件加速与国内 IP 库' : 'Interfaces, Selective Offload & GeoIP'}</h2>
              <p className="mt-0.5 text-xs text-[var(--muted)]">{zh ? '由 Sempre 独立维护直连 IPv4 TCP 软件 flowtable（切勿开启 LuCI 防火墙里的全局流量分载）；检测到 SQM/QoS 时自动关闭。' : 'Managed selective IPv4 TCP flowtable (keep generic fw4 flow_offloading off); automatically yields to SQM/QoS.'}</p>
            </div>
          </div>
          <Switch aria-label={zh ? '启用选择性软件加速' : 'Enable selective software offload'} checked={draft.software_offload} onChange={(software_offload) => patchDraft({ software_offload })} />
        </div>
        <div className="grid gap-4 md:grid-cols-2">
          <Field label={zh ? '接管 LAN 接口（留空自动识别 br* 与 wireguard）' : 'LAN interfaces (empty = auto br* & wireguard)'}>
            <Select mode="tags" className="w-full" value={draft.lan_interfaces} options={interfaceOptions} onChange={(vals) => patchDraft({ lan_interfaces: (vals as string[]).map(String) })} />
          </Field>
          <Field label={zh ? '软件加速 WAN 出口接口（留空自动从 ubus WAN 识别）' : 'Offload WAN interfaces (empty = auto ubus WAN)'}>
            <Select mode="tags" className="w-full" value={draft.offload_wan_interfaces} options={interfaceOptions} onChange={(vals) => patchDraft({ offload_wan_interfaces: (vals as string[]).map(String) })} />
          </Field>
        </div>
        <Field label={zh ? '国内 IPv4 列表源（cn_ip.txt，每 7 天通过代理规则自动刷新）' : 'Domestic IPv4 CIDR URL (refreshed weekly via proxy rules)'}>
          <div className="flex flex-wrap gap-2">
            <Input className="min-w-64 flex-1" value={draft.geoip_update_url} onChange={(e) => patchDraft({ geoip_update_url: e.target.value })} />
            <Button disabled={refreshGeoip.isPending} onClick={() => refreshGeoip.mutate()}>
              {refreshGeoip.isPending ? <Spinner /> : <RefreshCw size={16} />}
              {zh ? '立即更新 GeoIP' : 'Refresh GeoIP'}
            </Button>
          </div>
        </Field>
      </Card>
    </div>
  )
}

function issueMessage(issue: CaptureDnsTopologyIssue, corePort: number, frontPort: number | null, zh: boolean): string {
  switch (issue.code) {
    case 'dnsmasq_loop':
      return zh
        ? `检测到 dnsmasq 上游反向指向了本机 :${corePort}${frontPort ? ` 或 :${frontPort}` : ''}，会导致 DNS 死循环！请将 dnsmasq 上游恢复为纯运营商/国内公共 DNS。`
        : `dnsmasq upstream points back to localhost :${corePort}${frontPort ? ` or :${frontPort}` : ''}, causing a DNS loop! Use direct ISP/public upstreams in dnsmasq.`
    case 'adguard_port_53_conflict':
      return zh
        ? '检测到 AdGuard Home 监听在 53 端口，与默认架构冲突（会被重定向跳过或引发死循环）。建议将 AdGuard Home 改为 5553 端口并设为前置 DNS，保留 dnsmasq 在 53 端口。'
        : 'AdGuard Home is configured on port 53. Move AdGuard Home to port 5553 as Front DNS and keep dnsmasq on port 53.'
    case 'front_dns_not_listening':
      return zh
        ? `配置的前置 DNS 端口 :${frontPort} 当前未检测到监听进程（生效后将自动回退至核心 :${corePort}）。`
        : `Configured front DNS port :${frontPort} has no active listener (traffic will fall back to core :${corePort}).`
    case 'adguard_missing_core_upstream':
      return zh
        ? `AdGuard Home 的 upstream_dns 尚未包含 127.0.0.1:${corePort}，去广告放行后的域名将无法获得 sing-box 分流与 FakeIP。`
        : `AdGuard Home upstream_dns does not include 127.0.0.1:${corePort}; allowed queries will miss sing-box FakeIP routing.`
    case 'adguard_cache_optimistic':
      return zh
        ? '检测到 AdGuard Home 开启了乐观缓存（cache_optimistic: true），缓存过期的 FakeIP (198.18.x.x) 可能导致域名串号，建议在 ADG 设置中关闭乐观缓存。'
        : 'AdGuard Home has cache_optimistic enabled, which can serve stale FakeIP mappings. Disable optimistic caching in ADG.'
    case 'adguard_foreign_upstream':
      return zh
        ? '检测到 AdGuard Home 配置了境外加密 DNS 上游（如 Google/Cloudflare DoH/DoT）。路由器本机进程不走透明代理，直连境外 DNS 会超时卡顿，建议仅保留下方推荐的本机核心上游。'
        : 'AdGuard Home lists foreign encrypted DNS upstreams. Router host processes bypass TProxy and will time out; keep only the local sing-box upstream.'
    default:
      return issue.code
  }
}
