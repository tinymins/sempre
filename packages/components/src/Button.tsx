import type { ButtonHTMLAttributes, ReactNode, Ref } from "react";
import { cn } from "./utils";

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  /** Visual variant */
  variant?:
    | "primary"
    | "default"
    | "secondary"
    | "ghost"
    | "dashed"
    | "text"
    | "link"
    | "danger"
    | "unstyled";
  /** Size */
  size?: "xs" | "small" | "middle" | "normal" | "large" | "icon";
  /** Show loading spinner */
  loading?: boolean;
  /** Make the button full width */
  block?: boolean;
  /** Button shape */
  shape?: "default" | "circle" | "round";
  /** Icon placed before children */
  icon?: ReactNode;
  /** HTML submit type shortcut — maps to type="submit" */
  htmlType?: "button" | "submit" | "reset";
  /** Danger mode (can combine with variant) */
  danger?: boolean;
  /** Ref forwarding (React 19 style) */
  ref?: Ref<HTMLButtonElement>;
}

const variantClasses: Record<NonNullable<ButtonProps["variant"]>, string> = {
  primary:
    "bg-[var(--accent)] text-white hover:bg-[var(--accent-hover)] active:brightness-95 border-transparent",
  default:
    "bg-[var(--surface)] text-[var(--text)] border-[var(--border)] hover:bg-[var(--surface-hover)]",
  secondary:
    "bg-[var(--surface)] text-[var(--text)] border-[var(--border)] hover:bg-[var(--surface-hover)]",
  ghost:
    "bg-transparent text-[var(--muted)] border-transparent hover:bg-[var(--surface-hover)] hover:text-[var(--text)]",
  dashed:
    "bg-[var(--surface)] text-[var(--text)] border-[var(--border)] border-dashed hover:border-[var(--accent)] hover:text-[var(--accent-text)]",
  text: "bg-transparent text-[var(--text)] border-transparent hover:bg-[var(--surface-hover)]",
  link: "bg-transparent text-[var(--accent-text)] border-transparent underline hover:brightness-110 p-0 h-auto",
  danger:
    "bg-red-600 text-white hover:bg-red-700 border-transparent",
  unstyled: "",
};

const sizeClasses: Record<NonNullable<ButtonProps["size"]>, string> = {
  xs: "px-1.5 py-px text-[10px] h-5",
  small: "px-2.5 py-0.5 text-xs h-7",
  middle: "px-3 py-1 text-sm h-9",
  normal: "px-3 py-1 text-sm h-9",
  large: "px-4 py-1.5 text-base h-10",
  icon: "size-9 px-0",
};

export function Button({
  ref,
  variant = "default",
  size = "middle",
  loading = false,
  block = false,
  shape = "default",
  icon,
  htmlType,
  danger = false,
  className,
  disabled,
  children,
  type: nativeType,
  ...rest
}: ButtonProps) {
  const isDisabled = disabled || loading;
  const isUnstyled = variant === "unstyled";

  const shapeClass =
    shape === "circle"
      ? "!rounded-full !px-0 aspect-square"
      : shape === "round"
        ? "rounded-full"
        : "rounded-md";

  return (
    <button
      ref={ref}
      type={htmlType ?? nativeType ?? "button"}
      disabled={isDisabled}
      className={cn(
        "inline-flex shrink-0 items-center justify-center gap-1.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] select-none cursor-pointer",
        !isUnstyled && "border font-medium transition-colors duration-150",
        variantClasses[variant],
        !isUnstyled && variant !== "link" && sizeClasses[size],
        !isUnstyled && shapeClass,
        block && "w-full",
        isDisabled && "opacity-50 !cursor-not-allowed pointer-events-none",
        danger &&
          variant === "link" &&
          "!text-red-600 hover:!text-red-700 dark:!text-red-400 dark:hover:!text-red-300",
        danger &&
          variant !== "link" &&
          variant !== "danger" &&
          "!text-red-600 !border-transparent hover:!text-red-700 hover:!bg-red-500/10 dark:!text-red-400 dark:hover:!text-red-300",
        className,
      )}
      {...rest}
    >
      {loading ? (
        <svg className="h-4 w-4 animate-spin" viewBox="0 0 24 24" fill="none">
          <circle
            className="opacity-25"
            cx="12"
            cy="12"
            r="10"
            stroke="currentColor"
            strokeWidth="4"
          />
          <path
            className="opacity-75"
            fill="currentColor"
            d="M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4z"
          />
        </svg>
      ) : icon ? (
        <span className="inline-flex items-center justify-center shrink-0 [&>svg]:w-[1em] [&>svg]:h-[1em]">
          {icon}
        </span>
      ) : null}
      {children}
    </button>
  );
}
