import type { HTMLAttributes, ReactNode } from "react";
import { cn } from "./utils";

export interface CardProps
  extends Omit<HTMLAttributes<HTMLDivElement>, "title"> {
  /** Card title */
  title?: ReactNode;
  /** Extra content in the header (e.g. action buttons) */
  extra?: ReactNode;
  /** Size variant */
  size?: "default" | "small";
  /** Body padding preset ("none" renders children directly when no chrome slots are used) */
  padding?: "default" | "small" | "none";
  /** Remove border */
  bordered?: boolean;
  /** Loading state */
  loading?: boolean;
  /** Hoverable card */
  hoverable?: boolean;
  /** Card cover image */
  cover?: ReactNode;
  /** Card actions at bottom */
  actions?: ReactNode[];
  /** Custom body style */
  bodyStyle?: React.CSSProperties;
  /** Custom head style */
  headStyle?: React.CSSProperties;
  /** Ant Design v5 styles API */
  styles?: { body?: React.CSSProperties };
}

export function Card({
  title,
  extra,
  size = "default",
  padding,
  bordered = true,
  loading = false,
  hoverable = false,
  cover,
  actions,
  bodyStyle,
  headStyle,
  styles,
  className,
  children,
  ...rest
}: CardProps) {
  const hasHeader = Boolean(title || extra);
  const effectivePadding = padding ?? (size === "small" ? "small" : "default");
  const resolvedBodyStyle = styles?.body ? { ...styles.body, ...bodyStyle } : bodyStyle;
  const bare =
    effectivePadding === "none" &&
    !hasHeader &&
    !loading &&
    !cover &&
    !actions?.length &&
    !resolvedBodyStyle;

  return (
    <div
      className={cn(
        "rounded-lg bg-[var(--surface)] text-[var(--text)]",
        bordered ? "border border-[var(--border)]" : "shadow-sm",
        hoverable && "transition-colors hover:border-[var(--accent-muted)] cursor-pointer",
        className,
      )}
      {...rest}
    >
      {cover ? (
        <div className="rounded-t-lg overflow-hidden">{cover}</div>
      ) : null}
      {hasHeader ? (
        <div
          className={cn(
            "flex items-center justify-between gap-3 border-b border-[var(--border)]",
            size === "small" ? "px-3.5 py-2.5" : "px-5 py-3.5",
          )}
          style={headStyle}
        >
          {title ? (
            <div className="font-semibold text-sm text-[var(--text)]">{title}</div>
          ) : null}
          {extra ? <div className="ml-auto">{extra}</div> : null}
        </div>
      ) : null}
      {bare ? (
        children
      ) : (
        <div
          className={cn(
            effectivePadding === "none"
              ? "p-0"
              : effectivePadding === "small"
                ? "p-3"
                : "p-5",
            loading && "animate-pulse",
          )}
          style={resolvedBodyStyle}
        >
          {loading ? (
            <div className="space-y-3">
              <div className="h-4 bg-[var(--bg-skeleton)] rounded w-3/4" />
              <div className="h-4 bg-[var(--bg-skeleton)] rounded w-1/2" />
              <div className="h-4 bg-[var(--bg-skeleton)] rounded w-5/6" />
            </div>
          ) : (
            children
          )}
        </div>
      )}
      {actions?.length ? (
        <div className="flex border-t border-[var(--border)] divide-x divide-[var(--border)]">
          {actions.map((action, i) => (
            <div
              // biome-ignore lint/suspicious/noArrayIndexKey: static action list
              key={i}
              className="flex-1 flex items-center justify-center py-3 text-fg-secondary hover:text-accent cursor-pointer transition-colors"
            >
              {action}
            </div>
          ))}
        </div>
      ) : null}
    </div>
  );
}
