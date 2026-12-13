import { Button, PageTitle, Tabs } from '@acme/components'
import { ListFilter, Network, Plus, RefreshCw } from 'lucide-react'
import { useRef, useState } from 'react'
import { useI18n } from '../i18n/provider'
import { ProxyNodesPanel, type ProxyNodesPanelHandle } from './ProxyNodesPanel'
import { RelayEgressPanel } from './RelayEgressPanel'

export function ProxySettingsPage({ canManageRules }: { canManageRules: boolean }) {
  const { t } = useI18n()
  const [tab, setTab] = useState('nodes')
  const [nodesState, setNodesState] = useState({ configured: false, busy: false })
  const nodesRef = useRef<ProxyNodesPanelHandle>(null)

  return (
    <section className="min-w-0 space-y-5">
      <PageTitle title={t('proxies.title')} detail={t('proxies.description')}>
        {tab === 'nodes' ? (
          <>
            <Button icon={<RefreshCw size={15} />} onClick={() => nodesRef.current?.refresh()}>
              {t('proxies.refresh')}
            </Button>
            <Button
              variant="primary"
              icon={<Plus size={16} />}
              disabled={!nodesState.configured || nodesState.busy}
              onClick={() => nodesRef.current?.create()}
            >
              {t('proxies.add')}
            </Button>
          </>
        ) : null}
      </PageTitle>
      <Tabs
        destroyInactiveTabPane
        activeKey={tab}
        onChange={setTab}
        items={[
          {
            key: 'nodes',
            label: t('proxies.nodesTab'),
            icon: <Network size={16} />,
            children: <ProxyNodesPanel ref={nodesRef} onStateChange={setNodesState} />,
          },
          ...(canManageRules
            ? [
                {
                  key: 'rules',
                  label: t('proxies.rulesTab'),
                  icon: <ListFilter size={16} />,
                  children: <RelayEgressPanel />,
                },
              ]
            : []),
        ]}
      />
    </section>
  )
}
