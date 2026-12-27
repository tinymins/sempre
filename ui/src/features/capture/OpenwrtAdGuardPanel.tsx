import { useState } from 'react'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { ExternalLink, FileCode2, KeyRound, Play, PowerOff, RotateCw, Sparkles, Square } from 'lucide-react'
import { Alert, Checkbox, CodeEditor, InputNumber, Modal, Password, Select, useToast } from '@acme/components'
import { Badge, Button, Card, Field, Input, Spinner } from '../../components/ui'
import { api } from '../../lib/api'
import { useI18n } from '../../lib/i18n'
import { useSession } from '../../lib/session'
import type { AdGuardSystemStatus, CaptureSnapshot } from './types'

interface Props {
  snapshot: CaptureSnapshot
  onSynced: (next: CaptureSnapshot) => void
}

export function OpenwrtAdGuardPanel({ snapshot, onSynced }: Props) {
  const { locale } = useI18n()
  const zh = locale === 'zh-CN'
  const toast = useToast()
  const { session } = useSession()
  const queryClient = useQueryClient()
  const sys = snapshot.adguard_system
  const topo = snapshot.dns_topology

  const [setupOpen, setSetupOpen] = useState(false)
  const [setupDnsPort, setSetupDnsPort] = useState<number>(sys?.dns_port && sys.dns_port !== 53 ? sys.dns_port : 5553)
  const [setupWebPort, setSetupWebPort] = useState<number>(sys?.web_port || 3000)
  const [keepExtFile, setKeepExtFile] = useState<boolean>(Boolean(topo.adguard.upstream_dns_file))
  const [setupUser, setSetupUser] = useState<string>(sys?.usernames[0] || 'admin')
  const [setupPass, setSetupPass] = useState<string>('')

  const [pwdOpen, setPwdOpen] = useState(false)
  const [pwdUser, setPwdUser] = useState<string>(sys?.usernames[0] || 'admin')
  const [pwdValue, setPwdValue] = useState<string>('')

  const [bindOpen, setBindOpen] = useState(false)
  const [bindUser, setBindUser] = useState<string>(sys?.usernames[0] || 'admin')
  const [bindPass, setBindPass] = useState<string>('')

  const [yamlOpen, setYamlOpen] = useState(false)
  const [yamlText, setYamlText] = useState<string>('')
  const [yamlLoading, setYamlLoading] = useState(false)

  const setupMutation = useMutation({
    mutationFn: () =>
      api<CaptureSnapshot>(session!, '/adguard/setup', {
        method: 'POST',
        body: JSON.stringify({
          dns_port: setupDnsPort,
          web_port: setupWebPort,
          keep_upstream_file: keepExtFile,
          admin_username: setupUser.trim() || 'admin',
          admin_password: setupPass.trim(),
        }),
      }),
    onSuccess: (next) => {
      queryClient.setQueryData(['capture'], next)
      onSynced(next)
      setSetupOpen(false)
      setSetupPass('')
      toast.success(zh ? 'AdGuard Home 已自动配置、启动并接入透明网关！' : 'AdGuard Home configured, started, and linked to gateway capture.')
    },
    onError: (err: Error) => toast.error(err.message),
  })

  const serviceMutation = useMutation({
    mutationFn: (action: 'start' | 'stop' | 'restart' | 'disable') =>
      api<CaptureSnapshot>(session!, '/adguard/service', {
        method: 'POST',
        body: JSON.stringify({ action }),
      }),
    onSuccess: (next) => {
      queryClient.setQueryData(['capture'], next)
      onSynced(next)
      toast.success(zh ? 'AdGuard Home 服务状态已更新。' : 'AdGuard Home service updated.')
    },
    onError: (err: Error) => toast.error(err.message),
  })

  const resetPwdMutation = useMutation({
    mutationFn: () =>
      api<AdGuardSystemStatus>(session!, '/adguard/password', {
        method: 'POST',
        body: JSON.stringify({ username: pwdUser.trim() || 'admin', password: pwdValue }),
      }),
    onSuccess: (nextSys) => {
      queryClient.setQueryData(['capture'], { ...snapshot, adguard_system: nextSys })
      setPwdOpen(false)
      setPwdValue('')
      toast.success(zh ? `已重置 AdGuard Home 管理员（${pwdUser.trim() || 'admin'}）密码并生效。` : 'AdGuard Home admin password reset and applied.')
    },
    onError: (err: Error) => toast.error(err.message),
  })

  const bindAuthMutation = useMutation({
    mutationFn: () =>
      api<{ api_connected: boolean }>(session!, '/adguard/auth', {
        method: 'POST',
        body: JSON.stringify({ username: bindUser.trim() || 'admin', password: bindPass }),
      }),
    onSuccess: () => {
      queryClient.setQueryData(['capture'], {
        ...snapshot,
        adguard_system: sys ? { ...sys, api_connected: true } : sys,
      })
      setBindOpen(false)
      setBindPass('')
      toast.success(zh ? '已绑定 AdGuard Home QueryLog API 凭据（可用于网络诊断实时关联）。' : 'Linked AdGuard Home QueryLog API credentials.')
    },
    onError: (err: Error) => toast.error(err.message),
  })

  const saveYamlMutation = useMutation({
    mutationFn: () =>
      api<CaptureSnapshot>(session!, '/adguard/yaml', {
        method: 'PUT',
        body: JSON.stringify({ content: yamlText }),
      }),
    onSuccess: (next) => {
      queryClient.setQueryData(['capture'], next)
      onSynced(next)
      setYamlOpen(false)
      toast.success(zh ? 'YAML 配置已通过校验并重启生效。' : 'YAML validated and applied.')
    },
    onError: (err: Error) => toast.error(err.message),
  })

  if (!sys) return null

  const openNativePanel = () => {
    const port = sys.web_port || 3000
    window.open(`http://${window.location.hostname}:${port}`, '_blank', 'noopener,noreferrer')
  }

  const openYamlEditor = async () => {
    setYamlOpen(true)
    setYamlLoading(true)
    try {
      const res = await api<{ content: string }>(session!, '/adguard/yaml')
      setYamlText(res.content)
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err))
      setYamlOpen(false)
    } finally {
      setYamlLoading(false)
    }
  }

  return (
    <Card className="space-y-4 p-4 md:p-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="text-sm font-semibold">{zh ? '系统 AdGuard Home 托管（免 SSH）' : 'System AdGuard Home Management'}</h2>
            <Badge tone={sys.installed ? 'success' : 'neutral'}>
              {sys.installed ? `${zh ? '已安装' : 'Installed'}${sys.version ? ` ${sys.version}` : ''}` : (zh ? '未安装软件包' : 'Not installed')}
            </Badge>
            {sys.installed ? (
              <>
                <Badge tone={sys.running ? 'success' : 'warning'}>{sys.running ? (zh ? '运行中' : 'Running') : (zh ? '已停止' : 'Stopped')}</Badge>
                <Badge tone={sys.uci_enabled ? 'success' : 'neutral'}>{sys.uci_enabled ? (zh ? '开机自启' : 'Autostart') : (zh ? '未自启' : 'Disabled')}</Badge>
                {sys.initialized ? (
                  <Badge tone={sys.api_connected ? 'success' : 'neutral'}>
                    {sys.api_connected ? (zh ? 'QueryLog 已授权' : 'QueryLog Linked') : (zh ? 'QueryLog 未绑定' : 'QueryLog Unlinked')}
                  </Badge>
                ) : null}
              </>
            ) : null}
          </div>
          <p className="mt-1 text-xs text-[var(--muted)]">
            {sys.installed
              ? `${sys.config_path}${sys.initialized ? ` · Web :${sys.web_port ?? 3000} · DNS :${sys.dns_port ?? '-'}${sys.usernames.length ? ` · ${zh ? '管理员' : 'Admin'}: ${sys.usernames.join(', ')}` : ''}` : ` · ${zh ? '尚未初始化配置' : 'Not initialized yet'}`}`
              : (zh ? '未检测到 /usr/bin/AdGuardHome，可通过软件源安装 adguardhome 包后由 Sempre 一键托管。' : 'Install the official adguardhome package to manage it directly from Sempre.')}
          </p>
        </div>

        {sys.installed ? (
          <div className="flex flex-wrap items-center gap-2">
            <Button
              variant="primary"
              onClick={() => {
                setSetupDnsPort(sys.dns_port && sys.dns_port !== 53 ? sys.dns_port : 5553)
                setSetupWebPort(sys.web_port || 3000)
                setSetupUser(sys.usernames[0] || 'admin')
                setSetupOpen(true)
              }}
            >
              <Sparkles size={15} />
              {sys.initialized ? (zh ? '一键同步联动配置' : 'Sync & Enable ADG') : (zh ? '一键初始化并启用' : 'One-Click Setup')}
            </Button>
            {sys.initialized ? (
              <Button
                onClick={() => {
                  setPwdUser(sys.usernames[0] || 'admin')
                  setPwdValue('')
                  setPwdOpen(true)
                }}
              >
                <KeyRound size={15} />
                {zh ? '重置密码' : 'Reset Password'}
              </Button>
            ) : null}
            {sys.initialized && sys.usernames.length > 0 && !sys.api_connected ? (
              <Button
                onClick={() => {
                  setBindUser(sys.usernames[0] || 'admin')
                  setBindPass('')
                  setBindOpen(true)
                }}
              >
                <KeyRound size={15} />
                {zh ? '绑定日志凭据' : 'Link API'}
              </Button>
            ) : null}
            {sys.running ? (
              <Button onClick={openNativePanel}>
                <ExternalLink size={15} />
                {zh ? `打开面板 (:${sys.web_port ?? 3000})` : `Open UI (:${sys.web_port ?? 3000})`}
              </Button>
            ) : null}
          </div>
        ) : null}
      </div>

      {sys.installed && sys.initialized ? (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--border)] pt-3">
          <div className="flex flex-wrap items-center gap-2">
            {!sys.running ? (
              <Button disabled={serviceMutation.isPending} onClick={() => serviceMutation.mutate('start')}>
                <Play size={14} />{zh ? '启动服务' : 'Start'}
              </Button>
            ) : (
              <>
                <Button disabled={serviceMutation.isPending} onClick={() => serviceMutation.mutate('restart')}>
                  <RotateCw size={14} />{zh ? '重启服务' : 'Restart'}
                </Button>
                <Button disabled={serviceMutation.isPending} onClick={() => serviceMutation.mutate('stop')}>
                  <Square size={14} />{zh ? '暂停服务' : 'Stop'}
                </Button>
              </>
            )}
            {sys.uci_enabled || snapshot.settings.front_dns_port ? (
              <Button disabled={serviceMutation.isPending} onClick={() => serviceMutation.mutate('disable')}>
                <PowerOff size={14} />{zh ? '停用并切回核心 DNS' : 'Disable & revert to core'}
              </Button>
            ) : null}
          </div>
          <Button onClick={() => void openYamlEditor()}>
            <FileCode2 size={15} />
            {zh ? '高级 YAML 编辑' : 'Edit YAML'}
          </Button>
        </div>
      ) : null}

      <Modal
        open={setupOpen}
        title={zh ? '一键配置并启用 AdGuard Home 前置联动' : 'One-Click AdGuard Home Integration'}
        okText={zh ? '配置、启动并切换网关 DNS' : 'Configure, Start & Switch DNS'}
        cancelText={zh ? '取消' : 'Cancel'}
        confirmLoading={setupMutation.isPending}
        onCancel={() => setSetupOpen(false)}
        onOk={() => {
          if (!sys.initialized && setupPass.trim().length < 6) {
            toast.error(zh ? '首次初始化请设置至少 6 位的 AdGuard Home 管理员密码。' : 'Set an admin password of at least 6 characters for initial setup.')
            return
          }
          setupMutation.mutate()
        }}
      >
        <div className="space-y-4 py-1">
          <Alert
            type="info"
            showIcon
            message={zh
              ? `Sempre 将自动把 ADG DNS 绑定到 0.0.0.0:${setupDnsPort}，上游指向 sing-box (:${topo.core_dns_port}) 与局域网 dnsmasq (:${topo.dnsmasq.port || 53})，关闭乐观缓存，验证 DNS 响应后自动切换 nftables。`
              : `Configures ADG on 0.0.0.0:${setupDnsPort} -> sing-box (:${topo.core_dns_port}) & dnsmasq (:${topo.dnsmasq.port || 53}), disables optimistic cache, probes UDP DNS, and switches nftables.`}
          />
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label={zh ? 'ADG DNS 监听端口（勿用 53）' : 'ADG DNS port (non-53)'}>
              <InputNumber className="w-full" min={1024} max={65535} value={setupDnsPort} onChange={(v) => setSetupDnsPort(typeof v === 'number' ? v : 5553)} />
            </Field>
            <Field label={zh ? 'ADG 原生管理面板端口' : 'ADG Web UI port'}>
              <InputNumber className="w-full" min={1} max={65535} value={setupWebPort} onChange={(v) => setSetupWebPort(typeof v === 'number' ? v : 3000)} />
            </Field>
          </div>
          {!sys.initialized ? (
            <div className="grid gap-3 sm:grid-cols-2">
              <Field label={zh ? 'ADG 初始管理员用户名' : 'Initial ADG admin username'}>
                <Input value={setupUser} onChange={(e) => setSetupUser(e.target.value)} placeholder="admin" />
              </Field>
              <Field label={zh ? '初始管理员密码（至少 6 位）' : 'Initial password (min 6 chars)'}>
                <Password value={setupPass} onChange={(e) => setSetupPass(e.target.value)} placeholder="••••••••" />
              </Field>
            </div>
          ) : (
            <p className="text-xs text-[var(--muted)]">
              {zh
                ? '已保留现有 AdGuard Home 管理员账户与过滤规则不变；如需修改密码请使用主界面的「重置密码」按钮。'
                : 'Existing AdGuard Home admin accounts and filtering rules are kept untouched; use Reset Password to change credentials.'}
            </p>
          )}
          {topo.adguard.upstream_dns_file ? (
            <Checkbox checked={keepExtFile} onChange={(e) => setKeepExtFile(e.target.checked)}>
              {zh ? `保留当前外部上游文件 (${topo.adguard.upstream_dns_file}) 并自动挂载 ujail` : `Keep existing upstream_dns_file (${topo.adguard.upstream_dns_file})`}
            </Checkbox>
          ) : null}
        </div>
      </Modal>

      <Modal
        open={pwdOpen}
        title={zh ? '重置 AdGuard Home 管理员密码' : 'Reset AdGuard Home Password'}
        okText={zh ? '立即重置密码' : 'Reset Password'}
        cancelText={zh ? '取消' : 'Cancel'}
        confirmLoading={resetPwdMutation.isPending}
        onCancel={() => setPwdOpen(false)}
        onOk={() => {
          if (pwdValue.trim().length < 6) {
            toast.error(zh ? '新密码长度至少为 6 位。' : 'Password must be at least 6 characters.')
            return
          }
          resetPwdMutation.mutate()
        }}
      >
        <div className="space-y-4 py-1">
          <p className="text-xs text-[var(--muted)]">
            {zh
              ? '无需输入旧密码：Sempre 将安全停止服务、写入标准 bcrypt 密码哈希并通过配置检查后自动恢复运行。'
              : 'Stops AdGuard Home safely, writes a verified bcrypt hash into adguardhome.yaml, and restarts the service.'}
          </p>
          <Field label={zh ? '管理员用户名' : 'Admin username'}>
            {sys.usernames.length > 0 ? (
              <Select
                className="w-full"
                value={pwdUser || sys.usernames[0]}
                options={sys.usernames.map((name) => ({ value: name, label: name }))}
                onChange={(val) => setPwdUser(String(val ?? sys.usernames[0]))}
              />
            ) : (
              <Input value={pwdUser} onChange={(e) => setPwdUser(e.target.value)} placeholder="admin" />
            )}
          </Field>
          <Field label={zh ? '新密码（至少 6 位）' : 'New password (min 6 characters)'}>
            <Password value={pwdValue} onChange={(e) => setPwdValue(e.target.value)} placeholder="••••••••" />
          </Field>
        </div>
      </Modal>

      <Modal
        open={yamlOpen}
        size="large"
        title={`${zh ? '高级编辑' : 'Edit'} ${sys.config_path}`}
        okText={zh ? '校验并重启生效' : 'Validate & Apply'}
        cancelText={zh ? '取消' : 'Cancel'}
        confirmLoading={saveYamlMutation.isPending}
        onCancel={() => setYamlOpen(false)}
        onOk={() => {
          saveYamlMutation.mutate()
          return undefined
        }}
      >
        <div className="space-y-3 py-1">
          <Alert
            type="warning"
            showIcon
            message={zh
              ? '保存前会自动执行 AdGuardHome --check-config 校验，并按官方规范先停服务再原子写入；若新配置启动失败将自动回滚上一版。'
              : 'Runs AdGuardHome --check-config before stopping & writing atomically; automatically rolls back if startup fails.'}
          />
          {yamlLoading ? (
            <div className="grid h-64 place-items-center"><Spinner /></div>
          ) : (
            <CodeEditor value={yamlText} onChange={setYamlText} language="yaml" height={400} ariaLabel="AdGuard Home YAML" />
          )}
        </div>
      </Modal>
      <Modal
        open={bindOpen}
        title={zh ? '绑定现有 AdGuard Home 登录密码' : 'Link AdGuard Home API Password'}
        okText={zh ? '校验并绑定' : 'Verify & Link'}
        cancelText={zh ? '取消' : 'Cancel'}
        confirmLoading={bindAuthMutation.isPending}
        onCancel={() => setBindOpen(false)}
        onOk={() => {
          if (!bindPass) return
          bindAuthMutation.mutate()
        }}
      >
        <div className="space-y-3 py-1">
          <p className="text-xs text-[var(--muted)]">
            {zh
              ? '用于「网络诊断」读取本地 /control/querylog 展示过滤规则与缓存命中明细（若你通过上方的「重置密码」重设密码，系统会自动完成绑定）。'
              : 'Allows Network Diagnostics to query local /control/querylog for filter and cache trace correlation.'}
          </p>
          <Field label={zh ? '管理员用户名' : 'Admin username'}>
            <Input value={bindUser} onChange={(e) => setBindUser(e.target.value)} />
          </Field>
          <Field label={zh ? '当前密码' : 'Current password'}>
            <Password value={bindPass} onChange={(e) => setBindPass(e.target.value)} />
          </Field>
        </div>
      </Modal>
    </Card>
  )
}
