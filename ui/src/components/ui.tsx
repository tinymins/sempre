import type { HTMLAttributes } from 'react'
import {
  Button as AcmeButton,
  Card as AcmeCard,
  ConfirmDialog,
  EmptyState,
  Field,
  Input,
  PageTitle,
  Spinner,
  ToneBadge as Badge,
  type ButtonProps,
  type InputProps,
} from '@acme/components'

export { Badge, ConfirmDialog, EmptyState, Field, Input, PageTitle, Spinner, type ButtonProps, type InputProps }

export function Button({ type, variant = 'secondary', size = 'normal', ...props }: ButtonProps) {
  return <AcmeButton variant={variant} size={size} htmlType={type ?? (props.onClick ? 'button' : 'submit')} {...props} />
}

export function Card(props: HTMLAttributes<HTMLDivElement>) {
  return <AcmeCard padding="none" {...props} />
}
