import {
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Menu,
  type LucideIcon,
} from "lucide-react";
import { type CSSProperties, type ReactNode, useEffect, useState } from "react";
import { AcmeContentScope, AcmeProviders } from "./AcmeAppProvider";
import { Button } from "./Button";
import { cn } from "./utils";

export interface ConsoleNavItem {
  path: string;
  label: string;
  icon: LucideIcon;
  end?: boolean;
}

export interface ConsoleNavSection {
  key: string;
  label?: string;
  icon?: LucideIcon;
  collapsible?: boolean;
  active?: boolean;
  items: ConsoleNavItem[];
}

export interface ConsoleLinkRenderProps {
  className: (isActive: boolean) => string;
  children: ReactNode;
  onClick: () => void;
  title?: string;
  ariaLabel: string;
}

export interface ConsoleShellProps {
  brandIcon: ReactNode;
  brandTitle: string;
  brandSubtitle?: string;
  sections: ConsoleNavSection[];
  renderLink: (item: ConsoleNavItem, props: ConsoleLinkRenderProps) => ReactNode;
  sidebarFooter?: (collapsed: boolean) => ReactNode;
  headerStatus?: ReactNode;
  headerActions?: ReactNode;
  banner?: ReactNode;
  storageKey?: string;
  collapseLabel?: string;
  expandLabel?: string;
  menuLabel?: string;
  closeLabel?: string;
  children: ReactNode;
}

export function ConsoleShell({
  brandIcon,
  brandTitle,
  brandSubtitle,
  sections,
  renderLink,
  sidebarFooter,
  headerStatus,
  headerActions,
  banner,
  storageKey = "sempre.sidebar.collapsed",
  collapseLabel = "Collapse sidebar",
  expandLabel = "Expand sidebar",
  menuLabel = "Menu",
  closeLabel = "Close",
  children,
}: ConsoleShellProps) {
  const [mobileOpen, setMobileOpen] = useState(false);
  const [desktopCollapsed, setDesktopCollapsed] = useState(
    () => typeof localStorage !== "undefined" && localStorage.getItem(storageKey) === "true",
  );
  const [openSections, setOpenSections] = useState<Record<string, boolean>>({});

  useEffect(() => {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(storageKey, String(desktopCollapsed));
    }
  }, [desktopCollapsed, storageKey]);

  const sidebarAction = desktopCollapsed ? expandLabel : collapseLabel;
  const shellStyle = {
    "--shell-sidebar-width": desktopCollapsed ? "4rem" : "14rem",
    "--shell-sidebar-center-offset": desktopCollapsed ? "2rem" : "7rem",
  } as CSSProperties;

  return (
    <AcmeProviders>
      <div
        className="min-h-screen bg-[var(--background)] text-[var(--text)]"
        data-sidebar-collapsed={desktopCollapsed}
        style={shellStyle}
      >
        {mobileOpen ? (
          <button
            type="button"
            aria-label="Close navigation"
            className="fixed inset-0 z-30 bg-black/35 lg:hidden"
            onClick={() => setMobileOpen(false)}
          />
        ) : null}
        <aside
          id="primary-navigation"
          className={cn(
            "fixed inset-y-0 left-0 z-40 flex w-56 flex-col overflow-hidden border-r border-[var(--border)] bg-[var(--sidebar)] transition-[transform,width] duration-200 ease-out lg:w-[var(--shell-sidebar-width)] lg:translate-x-0",
            mobileOpen ? "translate-x-0" : "-translate-x-full",
          )}
        >
          <div
            className={cn(
              "flex h-16 shrink-0 items-center gap-3 border-b border-[var(--border)] px-4",
              desktopCollapsed && "lg:justify-center lg:px-0",
            )}
          >
            <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-[var(--accent)] text-white">
              {brandIcon}
            </span>
            <div className={cn("min-w-0", desktopCollapsed && "lg:sr-only")}>
              <p className="truncate font-semibold text-sm">{brandTitle}</p>
              {brandSubtitle ? (
                <p className="truncate text-xs text-[var(--muted)]">{brandSubtitle}</p>
              ) : null}
            </div>
            <Button
              className="ml-auto lg:hidden"
              size="icon"
              variant="ghost"
              title={closeLabel}
              onClick={() => setMobileOpen(false)}
            >
              <ChevronLeft size={18} />
            </Button>
          </div>
          <nav className={cn("flex-1 space-y-3 overflow-y-auto p-3", desktopCollapsed && "lg:p-2")}>
            {sections.map((section) => {
              const expanded = Boolean(section.active || openSections[section.key]);
              const open = !section.collapsible || expanded;
              const SectionIcon = section.icon;
              return (
                <div key={section.key} className="space-y-1">
                  {section.label ? (
                    section.collapsible ? (
                      <button
                        type="button"
                        title={desktopCollapsed ? section.label : undefined}
                        aria-expanded={expanded}
                        className={cn(
                          "flex h-8 w-full items-center gap-2 rounded-md px-3 text-xs font-semibold text-[var(--muted)] transition-colors hover:bg-[var(--surface-hover)] hover:text-[var(--text)]",
                          section.active && "text-[var(--accent-text)]",
                          desktopCollapsed && "lg:h-10 lg:justify-center lg:px-0",
                        )}
                        onClick={() =>
                          setOpenSections((prev) => ({ ...prev, [section.key]: !prev[section.key] }))
                        }
                      >
                        {SectionIcon ? <SectionIcon size={16} /> : null}
                        <span className={cn("flex-1 text-left", desktopCollapsed && "lg:sr-only")}>
                          {section.label}
                        </span>
                        <ChevronDown
                          className={cn(
                            "transition-transform",
                            expanded && "rotate-180",
                            desktopCollapsed && "lg:hidden",
                          )}
                          size={15}
                        />
                      </button>
                    ) : (
                      <p
                        className={cn(
                          "px-3 pt-2 text-[10px] font-semibold uppercase tracking-wider text-[var(--muted)]",
                          desktopCollapsed && "lg:hidden",
                        )}
                      >
                        {section.label}
                      </p>
                    )
                  ) : null}
                  {open
                    ? section.items.map((item) => {
                        const Icon = item.icon;
                        return renderLink(item, {
                          ariaLabel: item.label,
                          title: desktopCollapsed ? item.label : undefined,
                          onClick: () => setMobileOpen(false),
                          className: (isActive) =>
                            cn(
                              "flex h-10 items-center gap-3 rounded-md px-3 text-sm font-medium text-[var(--muted)] transition-colors hover:bg-[var(--surface-hover)] hover:text-[var(--text)]",
                              section.collapsible && "pl-7",
                              desktopCollapsed && "lg:justify-center lg:gap-0 lg:px-0",
                              isActive && "bg-[var(--accent-subtle)] text-[var(--accent-text)]",
                            ),
                          children: (
                            <>
                              <Icon size={18} />
                              <span className={cn(desktopCollapsed && "lg:sr-only")}>{item.label}</span>
                            </>
                          ),
                        });
                      })
                    : null}
                </div>
              );
            })}
          </nav>
          {sidebarFooter ? (
            <div className="border-t border-[var(--border)] p-3">
              {sidebarFooter(desktopCollapsed)}
            </div>
          ) : null}
        </aside>
        <div className="transition-[padding-left] duration-200 ease-out lg:pl-[var(--shell-sidebar-width)]">
          <header className="sticky top-0 z-20 flex h-16 items-center border-b border-[var(--border)] bg-[color:var(--background)]/95 px-4 backdrop-blur md:px-6">
            <Button
              className="mr-2 lg:hidden"
              size="icon"
              variant="ghost"
              title={menuLabel}
              onClick={() => setMobileOpen(true)}
            >
              <Menu size={19} />
            </Button>
            <Button
              className="mr-2 hidden lg:inline-flex"
              size="icon"
              variant="ghost"
              title={sidebarAction}
              aria-label={sidebarAction}
              aria-controls="primary-navigation"
              aria-expanded={!desktopCollapsed}
              onClick={() => setDesktopCollapsed((collapsed) => !collapsed)}
            >
              {desktopCollapsed ? <ChevronRight size={18} /> : <ChevronLeft size={18} />}
            </Button>
            {headerStatus ? <div className="flex min-w-0 items-center gap-2 text-sm">{headerStatus}</div> : null}
            {headerActions ? <div className="ml-auto flex items-center gap-1">{headerActions}</div> : null}
          </header>
          {banner}
          <main className="mx-auto w-full max-w-[1600px] p-4 md:p-6">
            <AcmeContentScope>{children}</AcmeContentScope>
          </main>
        </div>
      </div>
    </AcmeProviders>
  );
}
