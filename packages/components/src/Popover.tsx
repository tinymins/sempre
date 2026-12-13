import {
  autoUpdate,
  FloatingPortal,
  flip,
  offset,
  type Placement,
  shift,
  size,
  useClick,
  useDismiss,
  useFloating,
  useHover,
  useInteractions,
  useRole,
} from "@floating-ui/react";
import {
  cloneElement,
  isValidElement,
  type ReactElement,
  type ReactNode,
  useState,
} from "react";
import { cn } from "./utils";

export interface PopoverProps {
  /** Popover title */
  title?: ReactNode;
  /** Popover body content */
  content?: ReactNode;
  /** Placement */
  placement?:
    | Placement
    | "bottomLeft"
    | "bottomRight"
    | "topLeft"
    | "topRight"
    | "bottomCenter"
    | "topCenter";
  /** Trigger mode */
  trigger?: "click" | "hover";
  /** Trigger element */
  children: ReactElement;
  /** Open state controlled */
  open?: boolean;
  /** Open change callback */
  onOpenChange?: (open: boolean) => void;
  /** Override the floating panel className (replaces default styling) */
  popupClassName?: string;
  /** Override the content wrapper className */
  contentClassName?: string;
  /** Constrain height to fit within the viewport */
  fitViewport?: boolean;
}

export function Popover({
  title,
  content,
  placement: placementProp = "top",
  trigger = "hover",
  children,
  open: openProp,
  onOpenChange,
  popupClassName,
  contentClassName,
  fitViewport,
}: PopoverProps) {
  const [uncontrolledOpen, setUncontrolledOpen] = useState(false);
  const open = openProp ?? uncontrolledOpen;
  const setOpen = (v: boolean) => {
    if (openProp === undefined) setUncontrolledOpen(v);
    onOpenChange?.(v);
  };

  const placementMap: Record<string, Placement> = {
    bottomLeft: "bottom-start",
    bottomRight: "bottom-end",
    topLeft: "top-start",
    topRight: "top-end",
    bottomCenter: "bottom",
    topCenter: "top",
  };
  const placement = (placementMap[placementProp] ?? placementProp) as Placement;

  const middleware = [offset(6), flip(), shift({ padding: 5 })];
  if (fitViewport) {
    middleware.push(
      size({
        padding: 16,
        apply({ availableHeight, elements }) {
          Object.assign(elements.floating.style, {
            maxHeight: `${availableHeight}px`,
            overflowY: "auto",
          });
        },
      }),
    );
  }

  const { refs, floatingStyles, context } = useFloating({
    open,
    onOpenChange: setOpen,
    placement,
    middleware,
    whileElementsMounted: autoUpdate,
  });

  const click = useClick(context, { enabled: trigger === "click" });
  const hover = useHover(context, {
    enabled: trigger === "hover",
    delay: { open: 75, close: 150 },
  });
  const dismiss = useDismiss(context);
  const role = useRole(context);

  const { getReferenceProps, getFloatingProps } = useInteractions([
    click,
    hover,
    dismiss,
    role,
  ]);

  return (
    <>
      {isValidElement(children)
        ? cloneElement(children as ReactElement<Record<string, unknown>>, {
            ref: refs.setReference,
            ...getReferenceProps(),
          })
        : children}
      {open ? (
        <FloatingPortal>
          <div
            ref={refs.setFloating}
            style={floatingStyles}
            className={
              popupClassName ??
              cn(
                "z-[9999] max-w-xs overflow-hidden rounded-lg border border-[var(--border)] bg-[var(--surface)] p-3 shadow-lg",
              )
            }
            {...getFloatingProps()}
          >
            {title ? (
              <div className="relative font-medium text-sm text-[var(--text-primary)] mb-2">
                {title}
              </div>
            ) : null}
            {content ? (
              <div
                className={
                  contentClassName != null
                    ? cn("relative", contentClassName)
                    : "relative text-sm text-[var(--text-secondary)]"
                }
              >
                {content}
              </div>
            ) : null}
          </div>
        </FloatingPortal>
      ) : null}
    </>
  );
}
