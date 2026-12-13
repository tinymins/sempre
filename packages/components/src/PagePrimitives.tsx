import { type ReactNode, useState } from "react";
import { Checkbox } from "./Checkbox";
import { Empty } from "./Empty";
import { Modal } from "./Modal";
import { cn } from "./utils";

export type ToneBadgeTone = "neutral" | "success" | "warning" | "danger" | "info";

const badgeTones: Record<ToneBadgeTone, string> = {
  neutral: "bg-[var(--surface-hover)] text-[var(--muted)]",
  success: "bg-emerald-500/12 text-emerald-600 dark:text-emerald-400",
  warning: "bg-amber-500/14 text-amber-700 dark:text-amber-400",
  danger: "bg-red-500/12 text-red-600 dark:text-red-400",
  info: "bg-cyan-500/12 text-cyan-700 dark:text-cyan-400",
};

export function ToneBadge({
  children,
  tone = "neutral",
  className,
}: {
  children: ReactNode;
  tone?: ToneBadgeTone;
  className?: string;
}) {
  return (
    <span
      className={cn(
        "inline-flex h-6 items-center rounded px-2 text-xs font-medium",
        badgeTones[tone],
        className,
      )}
    >
      {children}
    </span>
  );
}

export function Field({
  label,
  hint,
  className,
  children,
}: {
  label: ReactNode;
  hint?: ReactNode;
  className?: string;
  children: ReactNode;
}) {
  return (
    <label className={cn("grid gap-1.5 text-sm font-medium text-[var(--text)]", className)}>
      <span>{label}</span>
      {children}
      {hint ? <span className="text-xs font-normal text-[var(--muted)]">{hint}</span> : null}
    </label>
  );
}

export function EmptyState({
  title,
  detail,
  action,
  className,
}: {
  title: ReactNode;
  detail?: ReactNode;
  action?: ReactNode;
  className?: string;
}) {
  return (
    <Empty
      className={cn(
        "min-h-52 rounded-lg border border-dashed border-[var(--border)] bg-[var(--surface)] px-6 text-center",
        className,
      )}
      description={
        <span className="grid max-w-md gap-1">
          <span className="font-semibold text-[var(--text)]">{title}</span>
          {detail ? <span>{detail}</span> : null}
        </span>
      }
    >
      {action ? <div className="mt-2">{action}</div> : null}
    </Empty>
  );
}

export function Spinner({ className }: { className?: string }) {
  return (
    <span
      className={cn(
        "inline-block size-4 animate-spin rounded-full border-2 border-current border-r-transparent",
        className,
      )}
      aria-label="loading"
    />
  );
}

export function PageTitle({
  title,
  detail,
  leading,
  children,
}: {
  title: ReactNode;
  detail?: ReactNode;
  leading?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="flex min-h-10 flex-wrap items-start justify-between gap-4">
      <div className="flex min-w-0 items-start gap-3">
        {leading}
        <div className="min-w-0">
          <h1 className="text-xl font-semibold tracking-tight text-[var(--text)]">{title}</h1>
          {detail ? <p className="mt-1 text-sm text-[var(--muted)]">{detail}</p> : null}
        </div>
      </div>
      {children ? <div className="flex flex-wrap items-center gap-2">{children}</div> : null}
    </div>
  );
}

export interface ConfirmDialogProps {
  open: boolean;
  title: string;
  detail: ReactNode;
  confirmLabel: string;
  cancelLabel: string;
  acknowledgement?: string;
  pending?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
  afterOpenChange?: (open: boolean) => void;
}

export function ConfirmDialog({
  open,
  title,
  detail,
  confirmLabel,
  cancelLabel,
  acknowledgement,
  pending = false,
  onCancel,
  onConfirm,
  afterOpenChange,
}: ConfirmDialogProps) {
  const [acknowledged, setAcknowledged] = useState(false);
  return (
    <Modal
      open={open}
      title={title}
      okText={confirmLabel}
      cancelText={cancelLabel}
      onOk={() => {
        onConfirm();
        return undefined;
      }}
      onCancel={onCancel}
      afterOpenChange={(nextOpen) => {
        if (!nextOpen) setAcknowledged(false);
        afterOpenChange?.(nextOpen);
      }}
      okButtonProps={{ danger: true, disabled: Boolean(acknowledgement && !acknowledged) }}
      cancelButtonProps={{ disabled: pending }}
      confirmLoading={pending}
      maskClosable={!pending}
      keyboard={!pending}
      closable={false}
      destroyOnClose
      centered
    >
      <div className="text-sm leading-6 text-[var(--muted)]">{detail}</div>
      {acknowledgement ? (
        <Checkbox
          className="mt-4 w-full items-start rounded-md border border-amber-500/40 bg-amber-500/8 p-3 leading-5"
          checked={acknowledged}
          disabled={pending}
          onChange={(event) => setAcknowledged(event.target.checked)}
        >
          {acknowledgement}
        </Checkbox>
      ) : null}
    </Modal>
  );
}
