import { useState } from 'react'
import CodeMirror from '@uiw/react-codemirror'
import { json } from '@codemirror/lang-json'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Braces, Pencil, Plus, Trash2 } from 'lucide-react'
import { Form, Modal, Select, Table, useToast, type TableColumn } from '@acme/components'
import { api } from '../lib/api'
import { useIsMobile } from '../hooks'
import { useI18n } from '../lib/i18n'
import { parseJSONC } from '../lib/jsonc'
import { useSession } from '../lib/session'
import { compareNumber, compareText } from '../lib/sort'
import type { CustomNode, SubscriptionCatalogResponse, SubscriptionProfile } from '../lib/types'
import { Badge, Button, Card, EmptyState, Field, Input, PageTitle } from '../components/ui'

const exampleNode = {
  name: 'edge',
  type: 'vless',
  server: 'edge.example.com',
  port: 443,
  uuid: '00000000-0000-0000-0000-000000000000',
  tls: true,
  servername: 'edge.example.com',
}

export function CustomNodes() {
  const { t } = useI18n()
  const { session } = useSession()
  const queryClient = useQueryClient()
  const toast = useToast()
  const [editorTarget, setEditorTarget] = useState<CustomNode | 'new' | null>(null)
  const [editorOpen, setEditorOpen] = useState(false)
  const [editorGeneration, setEditorGeneration] = useState(0)
  const nodes = useQuery({ queryKey: ['custom-nodes'], queryFn: () => api<{ nodes: CustomNode[] }>(session!, '/custom-nodes') })
  const catalog = useQuery({ queryKey: ['subscriptions'], queryFn: () => api<SubscriptionCatalogResponse>(session!, '/subscriptions') })
  const invalidate = () => Promise.all([
    queryClient.invalidateQueries({ queryKey: ['custom-nodes'] }),
    queryClient.invalidateQueries({ queryKey: ['subscriptions'] }),
    queryClient.invalidateQueries({ queryKey: ['system'] }),
    queryClient.invalidateQueries({ queryKey: ['runtime', 'status'] }),
  ])
  const remove = useMutation({
    mutationFn: (id: string) => api(session!, `/custom-nodes/${id}`, { method: 'DELETE' }),
    onSuccess: () => { toast.success(t('operationDone')); void invalidate() },
    onError: (error) => toast.error(error.message),
  })
  const reorder = useMutation({
    mutationFn: (reordered: CustomNode[]) => api<{ nodes: CustomNode[] }>(session!, '/custom-nodes/order', { method: 'PUT', body: JSON.stringify({ node_ids: reordered.map((node) => node.id) }) }),
    onMutate: async (reordered) => {
      await queryClient.cancelQueries({ queryKey: ['custom-nodes'] })
      const previous = queryClient.getQueryData<{ nodes: CustomNode[] }>(['custom-nodes'])
      queryClient.setQueryData(['custom-nodes'], { nodes: reordered })
      return previous
    },
    onSuccess: (data) => queryClient.setQueryData(['custom-nodes'], data),
    onError: (error, _reordered, previous) => {
      if (previous) queryClient.setQueryData(['custom-nodes'], previous)
      toast.error(error.message)
    },
    onSettled: () => queryClient.invalidateQueries({ queryKey: ['custom-nodes'] }),
  })
  const openEditor = (target: CustomNode | 'new') => {
    setEditorTarget(target)
    setEditorGeneration((current) => current + 1)
    setEditorOpen(true)
  }
  const finishEditorClose = (open: boolean) => {
    if (!open) setEditorTarget(null)
  }
  const nodeSubscriptions = (node: CustomNode) =>
    catalog.data?.profiles
      .filter((profile) => profile.custom_node_ids.includes(node.id))
      .map((profile) => profile.name || t('defaultSubscriptionSet'))
      .join(', ') || ''
  const columns: Array<TableColumn<CustomNode>> = [
    { title: t('profileName'), dataIndex: 'name', sorter: (left, right) => compareText(left.name, right.name), render: (value) => <span className="font-medium">{value}</span> },
    { title: t('type'), key: 'type', sorter: (left, right) => compareText(left.proxy.type, right.proxy.type), render: (_value, node) => <Badge>{String(node.proxy.type || '')}</Badge> },
    { title: t('host'), key: 'host', sorter: (left, right) => compareText(left.proxy.server, right.proxy.server) || compareNumber(left.proxy.port, right.proxy.port), render: (_value, node) => <span className="font-mono text-xs">{String(node.proxy.server || '')}:{String(node.proxy.port || '')}</span> },
    { title: 'ID', dataIndex: 'id', sorter: (left, right) => compareText(left.id, right.id), render: (value) => <span className="font-mono text-xs text-[var(--muted)]">{value}</span> },
    { title: t('subscriptionSets'), key: 'subscriptions', sorter: (left, right) => compareText(nodeSubscriptions(left), nodeSubscriptions(right)), render: (_value, node) => <span>{nodeSubscriptions(node) || '—'}</span> },
    { title: '', key: 'actions', width: 112, render: (_value, node) => <div className="flex justify-end gap-1"><Button size="small" variant="ghost" title={t('editNode')} aria-label={t('editNode')} disabled={!catalog.data || catalog.isError} onClick={() => openEditor(node)}><Pencil size={14} /></Button><Button size="small" variant="ghost" title={t('remove')} aria-label={t('remove')} onClick={() => remove.mutate(node.id)}><Trash2 size={14} /></Button></div> },
  ]
  return <div className="space-y-5">
    <PageTitle title={t('customNodes')}><Button variant="primary" disabled={!catalog.data || catalog.isError} onClick={() => openEditor('new')}><Plus size={16} />{t('addNode')}</Button></PageTitle>
    {catalog.error ? <p role="alert" className="text-sm text-red-600">{catalog.error.message}</p> : null}
    <Card className="overflow-hidden">
      <Table<CustomNode> rowKey="id" loading={nodes.isLoading || catalog.isLoading} pagination={false} columns={columns} dataSource={nodes.data?.nodes || []} onReorder={(reordered) => reorder.mutate(reordered)} sortDisabled={reorder.isPending} scroll={{ x: 840 }} locale={{ emptyText: <EmptyState title={t('noData')} detail={t('noDataDetail')} action={<Button disabled={!catalog.data || catalog.isError} onClick={() => openEditor('new')}><Plus size={16} />{t('addNode')}</Button>} /> }} />
    </Card>
    {editorTarget ? <NodeEditor key={editorGeneration} open={editorOpen} node={editorTarget === 'new' ? undefined : editorTarget} profiles={catalog.data?.profiles ?? []} onClose={() => setEditorOpen(false)} afterOpenChange={finishEditorClose} onSettled={invalidate} onSaved={() => { setEditorOpen(false); toast.success(t('operationDone')) }} /> : null}
  </div>
}

function NodeEditor({ open, node, profiles, onClose, onSaved, onSettled, afterOpenChange }: { open: boolean; node?: CustomNode; profiles: SubscriptionProfile[]; onClose: () => void; onSaved: () => void; onSettled: () => Promise<unknown>; afterOpenChange: (open: boolean) => void }) {
  const { t } = useI18n()
  const toast = useToast()
  const { session } = useSession()
  const isMobile = useIsMobile()
  const [name, setName] = useState(node?.name || '')
  const [content, setContent] = useState(() => `${JSON.stringify(node?.proxy || exampleNode, null, 2)}\n`)
  const [selectedIDs, setSelectedIDs] = useState(() => profiles.filter((profile) => node ? profile.custom_node_ids.includes(node.id) : profile.mode !== 'remote').map((profile) => profile.id))
  const [error, setError] = useState('')
  const save = useMutation({
    mutationFn: () => {
      const proxy = parseJSONC<Record<string, unknown>>(content)
      if (!proxy.name && name) proxy.name = name
      const body = { name: name || String(proxy.name || ''), proxy, subscription_ids: selectedIDs }
      return api<CustomNode>(session!, node ? `/custom-nodes/${node.id}` : '/custom-nodes', { method: node ? 'PUT' : 'POST', body: JSON.stringify(body) })
    },
    onSuccess: onSaved,
    onError: (cause) => toast.error(cause.message),
    onSettled,
  })
  const handleSave = () => {
    setError('')
    try {
      parseJSONC(content)
      save.mutate()
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
    }
  }
  return (
    <Modal
      open={open}
      title={<span className="flex items-center gap-2"><Braces size={18} className="text-emerald-600" />{node ? t('editNode') : t('addNode')}</span>}
      size={isMobile ? 'full' : 'default'}
      width={isMobile ? undefined : 900}
      okText={t('save')}
      cancelText={t('cancel')}
      onOk={() => {
        handleSave()
        return undefined
      }}
      onCancel={onClose}
      afterOpenChange={afterOpenChange}
      confirmLoading={save.isPending}
      cancelButtonProps={{ disabled: save.isPending }}
      maskClosable={!save.isPending}
      keyboard={!save.isPending}
      closable={!save.isPending}
      destroyOnClose
      centered={!isMobile}
    >
      <div className="grid gap-4">
        <Field label={t('profileName')}><Input value={name} onChange={(event) => setName(event.target.value)} /></Field>
        <Form.Item label={t('subscriptionSets')} extra={t('nodeSubscriptionsHint')} className="mb-0">
          <Select mode="multiple" showSearch allowClear className="w-full" value={selectedIDs} onChange={setSelectedIDs} disabled={save.isPending} placeholder={t('selectSubscriptionSets')} options={profiles.map((profile) => ({ value: profile.id, label: `${profile.name || t('defaultSubscriptionSet')}${profile.mode === 'remote' ? ` (${t('readOnly')})` : ''}`, disabled: profile.mode === 'remote' }))} />
        </Form.Item>
        <Field label={t('nodeJSON')}><div className="overflow-hidden rounded-md border border-[var(--border)]"><CodeMirror value={content} height="min(58vh, 560px)" extensions={[json()]} theme="dark" onChange={setContent} /></div></Field>
        {error ? <p role="alert" className="text-sm text-red-600">{error}</p> : null}
      </div>
    </Modal>
  )
}
