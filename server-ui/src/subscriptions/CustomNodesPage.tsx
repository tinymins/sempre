import { useModalState } from '../use-modal-state'
import { Button, Card, EmptyState, PageTitle, Popconfirm, Table, ToneBadge, Tooltip, compareText, useToast } from '@acme/components'
import { Edit3, Plus, Trash2 } from 'lucide-react'
import { useCallback, useEffect, useState } from 'react'
import { subscriptionApi } from './api'
import { CustomNodeEditor } from './CustomNodeEditor'
import type { CustomNode, Subscription, UserBrief } from './types'
import { useI18n } from '../i18n/provider'

export function CustomNodesPage({ currentUserId }: { currentUserId: string }) {
  const { t, number } = useI18n()
  const toast = useToast()
  const [nodes, setNodes] = useState<CustomNode[]>([])
  const [subscriptions, setSubscriptions] = useState<Subscription[] | null>(null)
  const [users, setUsers] = useState<UserBrief[] | null>(null)
  const { value: editing, show: setEditing, close: closeEditor, ...editorModal } = useModalState<string | null>()
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [subscriptionsError, setSubscriptionsError] = useState('')
  const [usersError, setUsersError] = useState('')
  const loadNodes = useCallback(async () => {
    setLoading(true)
    setError('')
    try {
      setNodes(await subscriptionApi.customNodes())
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason))
    } finally { setLoading(false) }
  }, [])
  const loadSubscriptions = async () => {
    setSubscriptionsError('')
    try { setSubscriptions(await subscriptionApi.list()) }
    catch (reason) { setSubscriptionsError(reason instanceof Error ? reason.message : String(reason)) }
  }
  const loadUsers = async () => {
    setUsersError('')
    try { setUsers(await subscriptionApi.users()) }
    catch (reason) { setUsersError(reason instanceof Error ? reason.message : String(reason)) }
  }
  useEffect(() => {
    let active = true
    void subscriptionApi.customNodes().then((next) => { if (active) setNodes(next) })
      .catch((reason) => { if (active) setError(reason instanceof Error ? reason.message : String(reason)) })
      .finally(() => { if (active) setLoading(false) })
    void subscriptionApi.list().then((next) => { if (active) setSubscriptions(next) })
      .catch((reason) => { if (active) setSubscriptionsError(reason instanceof Error ? reason.message : String(reason)) })
    void subscriptionApi.users().then((next) => { if (active) setUsers(next) })
      .catch((reason) => { if (active) setUsersError(reason instanceof Error ? reason.message : String(reason)) })
    return () => { active = false }
  }, [])
  const remove = async (id: string) => {
    try {
      await subscriptionApi.removeCustomNode(id)
      toast.success(t('common.deleted'))
      await loadNodes()
    } catch (reason) { toast.error(reason instanceof Error ? reason.message : String(reason)) }
  }
  return <section className="space-y-5">
    <PageTitle title={t('nodes.title')} detail={t('nodes.subtitle')}>
      <Button variant="primary" icon={<Plus size={16} />} onClick={() => setEditing(null)}>{t('nodes.new')}</Button>
    </PageTitle>
    {error ? <Card><p role="alert" className="text-sm text-red-600">{error}</p><Button size="small" className="mt-2" onClick={() => void loadNodes()}>{t('common.retry')}</Button></Card> : null}
    <Table<CustomNode> rowKey="id" dataSource={nodes} loading={loading} pagination={false} scroll={{ x: 930 }} columns={[
      { title: t('common.node'), width: 200, minWidth: 200, ellipsis: true, sorter: (left, right) => compareText(left.name, right.name), render: (_, node) => <Tooltip title={node.name}><span className="block truncate font-medium">{node.name}</span></Tooltip> },
      { title: t('common.protocol'), width: 110, minWidth: 110, className: 'whitespace-nowrap', sorter: (left, right) => compareText(left.proxyType, right.proxyType), render: (_, node) => <ToneBadge>{node.proxyType}</ToneBadge> },
      { title: t('common.server'), width: 230, minWidth: 230, ellipsis: true, sorter: (left, right) => compareText(left.server, right.server) || left.port - right.port, render: (_, node) => <Tooltip title={`${node.server}:${node.port}`}><span className="block truncate font-mono text-xs">{node.server}:{node.port}</span></Tooltip> },
      { title: t('nodes.creator'), width: 160, minWidth: 160, ellipsis: true, sorter: (left, right) => compareText(left.creator.name, right.creator.name), render: (_, node) => <Tooltip title={node.creator.name}><span className="block truncate">{node.creator.name}</span></Tooltip> },
      { title: t('nodes.assignedConfigs'), width: 130, minWidth: 130, className: 'whitespace-nowrap tabular-nums', sorter: (left, right) => left.assignments.length - right.assignments.length, render: (_, node) => number(node.assignments.length) },
      { title: t('common.actions'), width: 100, minWidth: 100, className: 'whitespace-nowrap', render: (_, node) => <div className="flex gap-1">{node.canEdit ? <Button size="small" variant="ghost" icon={<Edit3 size={14} />} aria-label={`${t('common.edit')} ${node.name}`} onClick={() => setEditing(node.id)} /> : null}{node.canManageAuthorization ? <Popconfirm title={t('nodes.deleteTitle')} description={t('nodes.deleteHint')} okText={t('common.delete')} cancelText={t('common.cancel')} onConfirm={() => remove(node.id)} okType="danger"><Button size="small" variant="ghost" danger icon={<Trash2 size={14} />} aria-label={`${t('common.delete')} ${node.name}`} /></Popconfirm> : null}</div> },
    ]} locale={{ emptyText: <EmptyState className="border-0" title={t('nodes.empty')} action={<Button onClick={() => setEditing(null)} icon={<Plus size={15} />}>{t('nodes.new')}</Button>} /> }} />
    {editing !== undefined ? <CustomNodeEditor {...editorModal} nodeId={editing} currentUserId={currentUserId} users={users} subscriptions={subscriptions} usersError={usersError} subscriptionsError={subscriptionsError} retryUsers={loadUsers} retrySubscriptions={loadSubscriptions} onClose={closeEditor} onSaved={() => { closeEditor(); void loadNodes() }} /> : null}
  </section>
}
