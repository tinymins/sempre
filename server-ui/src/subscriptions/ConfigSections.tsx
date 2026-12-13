import { Form, Select } from '@acme/components'
import { useI18n } from '../i18n/provider'
import type { SubscriptionDraft, UserBrief } from './types'

export function AuthorizationFields({
  draft,
  users,
  canManageAuthorization,
  update,
}: {
  draft: SubscriptionDraft
  users: UserBrief[] | null
  canManageAuthorization: boolean
  update: (patch: Partial<SubscriptionDraft>) => void
}) {
  const { t } = useI18n()
  return (
    <Form.Item
      label={t('editor.authorizedUsers')}
      extra={!canManageAuthorization ? t('editor.ownerOnly') : undefined}
    >
      <Select
        mode="multiple"
        value={draft.authorizedUserIds}
        disabled={!canManageAuthorization || users === null}
        options={users?.map((user) => ({ value: user.id, label: `${user.name} (${user.email})` })) ?? []}
        onChange={(next) => update({ authorizedUserIds: next as string[] })}
        showSearch
        placeholder={t('editor.authorizedUsers')}
        className="w-full"
      />
    </Form.Item>
  )
}
