import { type ReactNode } from "react";
import type { TabItem } from "./Tabs";
import { cn } from "./utils";

export function TabPanels({
  items,
  activeKey,
  destroyInactiveTabPane,
  className,
}: {
  items: TabItem[];
  activeKey: string;
  destroyInactiveTabPane: boolean;
  className?: string;
}) {
  return (
    <div className={className}>
      {items.map((item) => {
        const isActive = activeKey === item.key;
        if (destroyInactiveTabPane && !isActive) return null;
        return (
          <div
            key={item.key}
            className={cn(!isActive && "hidden")}
            role="tabpanel"
          >
            {item.children}
          </div>
        );
      })}
    </div>
  );
}

// ── Line / Card Tabs ──

export function LineTabs({
  items,
  activeKey,
  handleChange,
  tabBarExtraContent,
  size,
  type,
  centered,
  destroyInactiveTabPane,
  hasChildren,
  className,
}: {
  items: TabItem[];
  activeKey: string;
  handleChange: (key: string) => void;
  tabBarExtraContent?: ReactNode;
  size: "small" | "middle" | "large";
  type: "line" | "card" | "pill" | "segment";
  centered: boolean;
  destroyInactiveTabPane: boolean;
  hasChildren: boolean;
  className?: string;
}) {
  const sizeClass = {
    small: "h-9 px-2.5 text-xs",
    middle: "h-11 px-3 text-sm",
    large: "h-12 px-4 text-base",
  }[size];

  return (
    <div className={className}>
      <div className="flex items-center border-b border-[var(--border)] select-none">
        <div
          className={cn(
            "flex min-w-0 flex-1 gap-1 overflow-x-auto",
            centered && "justify-center",
          )}
        >
          {items.map((item) => {
            const active = activeKey === item.key;
            return (
              <button
                key={item.key}
                type="button"
                disabled={item.disabled}
                className={cn(
                  "flex shrink-0 items-center gap-2 whitespace-nowrap font-medium cursor-pointer",
                  sizeClass,
                  type === "card"
                    ? cn(
                        "rounded-t-md border border-b-0 border-[var(--border)] -mb-px",
                        active
                          ? "bg-[var(--surface)] text-[var(--accent-text)]"
                          : "bg-[var(--background)] text-[var(--muted)] hover:text-[var(--text)]",
                      )
                    : cn(
                        "border-b-2",
                        active
                          ? "border-[var(--accent)] text-[var(--accent-text)]"
                          : "border-transparent text-[var(--muted)] hover:text-[var(--text)]",
                      ),
                  item.disabled && "opacity-50 !cursor-not-allowed",
                )}
                onClick={() => !item.disabled && handleChange(item.key)}
              >
                {item.icon ? (
                  <span className="inline-flex shrink-0 items-center [&>svg]:size-4">
                    {item.icon}
                  </span>
                ) : null}
                <span>{item.label}</span>
              </button>
            );
          })}
        </div>
        {tabBarExtraContent ? (
          <div className="ml-auto shrink-0 pl-2">{tabBarExtraContent}</div>
        ) : null}
      </div>
      {hasChildren && (
        <TabPanels
          className="pt-5"
          items={items}
          activeKey={activeKey}
          destroyInactiveTabPane={destroyInactiveTabPane}
        />
      )}
    </div>
  );
}

// ── Pill Tabs ──

export function PillTabs({
  items,
  activeKey,
  handleChange,
  tabBarExtraContent,
  size,
  centered,
  destroyInactiveTabPane,
  hasChildren,
  className,
}: {
  items: TabItem[];
  activeKey: string;
  handleChange: (key: string) => void;
  tabBarExtraContent?: ReactNode;
  size: "small" | "middle" | "large";
  centered: boolean;
  destroyInactiveTabPane: boolean;
  hasChildren: boolean;
  className?: string;
}) {
  const sizeClass = {
    small: "h-7 px-2.5 text-xs",
    middle: "h-8 px-3 text-sm",
    large: "h-9 px-4 text-base",
  }[size];

  return (
    <div className={className}>
      <div className={cn("flex flex-wrap items-center gap-1 select-none", centered && "justify-center")}>
        {items.map((item) => (
          <button
            key={item.key}
            type="button"
            disabled={item.disabled}
            className={cn(
              "inline-flex shrink-0 items-center gap-1.5 rounded-md font-medium cursor-pointer",
              sizeClass,
              activeKey === item.key
                ? "bg-[var(--accent-subtle)] text-[var(--accent-text)]"
                : "text-[var(--muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text)]",
              item.disabled && "opacity-50 !cursor-not-allowed",
            )}
            onClick={() => !item.disabled && handleChange(item.key)}
          >
            {item.icon ? (
              <span className="inline-flex shrink-0 items-center [&>svg]:size-3.5">
                {item.icon}
              </span>
            ) : null}
            <span>{item.label}</span>
          </button>
        ))}
        {tabBarExtraContent ? (
          <div className="ml-auto shrink-0">{tabBarExtraContent}</div>
        ) : null}
      </div>
      {hasChildren && (
        <TabPanels
          className="pt-4"
          items={items}
          activeKey={activeKey}
          destroyInactiveTabPane={destroyInactiveTabPane}
        />
      )}
    </div>
  );
}

// ── Segment Tabs ──

export function SegmentTabs({
  items,
  activeKey,
  handleChange,
  size,
  destroyInactiveTabPane,
  hasChildren,
  className,
}: {
  items: TabItem[];
  activeKey: string;
  handleChange: (key: string) => void;
  size: "small" | "middle" | "large";
  destroyInactiveTabPane: boolean;
  hasChildren: boolean;
  className?: string;
}) {
  const sizeClass = {
    small: "px-2 py-1 text-xs",
    middle: "px-2.5 py-1.5 text-xs",
    large: "px-3 py-2 text-sm",
  }[size];

  return (
    <div className={className}>
      <div className="flex gap-1 rounded-lg border border-[var(--border)] bg-[var(--background)] p-1 select-none">
        {items.map((item) => (
          <button
            key={item.key}
            type="button"
            disabled={item.disabled}
            className={cn(
              "flex min-w-0 flex-1 items-center justify-center gap-2 rounded-md font-medium cursor-pointer",
              sizeClass,
              activeKey === item.key
                ? "bg-[var(--surface)] text-[var(--text)] shadow-xs"
                : "text-[var(--muted)] hover:bg-[var(--surface-hover)]/70 hover:text-[var(--text)]",
              item.disabled && "opacity-50 !cursor-not-allowed",
            )}
            onClick={() => !item.disabled && handleChange(item.key)}
          >
            {item.icon}
            <span className="truncate">{item.label}</span>
          </button>
        ))}
      </div>
      {hasChildren && (
        <TabPanels
          className="pt-4"
          items={items}
          activeKey={activeKey}
          destroyInactiveTabPane={destroyInactiveTabPane}
        />
      )}
    </div>
  );
}

// ── Left (Vertical) Tabs ──

export function LeftTabs({
  items,
  activeKey,
  handleChange,
  tabBarExtraContent,
  tabBarHeader,
  size,
  destroyInactiveTabPane,
  hasChildren,
  className,
  contentClassName,
}: {
  items: TabItem[];
  activeKey: string;
  handleChange: (key: string) => void;
  tabBarExtraContent?: ReactNode;
  tabBarHeader?: ReactNode;
  size: "small" | "middle" | "large";
  destroyInactiveTabPane: boolean;
  hasChildren: boolean;
  className?: string;
  contentClassName?: string;
}) {
  const sizeClass = {
    small: "px-2.5 py-2 text-xs",
    middle: "px-3 py-2.5 text-sm",
    large: "px-4 py-3 text-base",
  }[size];

  return (
    <div
      className={cn("grid h-full overflow-hidden", className)}
      style={{ gridTemplateColumns: "188px 1fr" }}
    >
      <div className="flex flex-col overflow-hidden border-r border-[var(--border)] bg-[var(--sidebar)] select-none">
        {tabBarHeader}
        <div className="flex-1 overflow-y-auto px-2 pt-3">
          {items.map((item) => (
            <button
              key={item.key}
              type="button"
              disabled={item.disabled}
              onClick={() => !item.disabled && handleChange(item.key)}
              className={cn(
                "mb-0.5 flex w-full items-center gap-2.5 rounded-md text-left font-medium cursor-pointer",
                sizeClass,
                activeKey === item.key
                  ? "bg-[var(--accent-subtle)] text-[var(--accent-text)]"
                  : "text-[var(--muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text)]",
                item.disabled && "opacity-50 !cursor-not-allowed",
              )}
            >
              {item.icon && <span className="shrink-0">{item.icon}</span>}
              <span className="leading-tight">{item.label}</span>
            </button>
          ))}
          {tabBarExtraContent}
        </div>
      </div>
      {hasChildren && (
        <div className="flex min-h-0 flex-col">
          <div
            className={cn("flex-1 overflow-y-auto px-6 py-5", contentClassName)}
            style={{ scrollbarWidth: "thin" }}
          >
            <TabPanels
              items={items}
              activeKey={activeKey}
              destroyInactiveTabPane={destroyInactiveTabPane}
            />
          </div>
        </div>
      )}
    </div>
  );
}
