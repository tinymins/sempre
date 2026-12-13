import type { FieldOrigin } from "@acme/types";
import { CodePanel } from "@acme/components";
import { ChevronDown, ChevronsUpDown, ChevronUp } from "lucide-react";
import { useCallback, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  buildSortedProvenanceRows,
  formatCellValue,
  getSourceDescription,
  isDescendant,
  type ProvenanceSort,
  type ProvenanceSortKey,
} from "./provenanceRows";

// ─── Exports ───

/** Read-only JSON syntax highlighter */
export function SyntaxJsonViewer({
  data,
  maxHeight,
}: {
  data: unknown;
  maxHeight?: number;
}) {
  return (
    <CodePanel maxHeight={maxHeight ?? 400} bodyClassName="font-mono text-xs leading-5">
      <JsonNode value={data} indent={0} isLast />
    </CodePanel>
  );
}

// ─── JSON recursive renderer ───

function JsonNode({
  value,
  path = "",
  indent,
  isLast,
}: {
  value: unknown;
  path?: string;
  indent: number;
  isLast: boolean;
}) {
  if (value === null)
    return <span className="text-gray-500">null{!isLast && ","}</span>;
  if (typeof value === "boolean")
    return (
      <span className="text-purple-600 dark:text-purple-400">
        {String(value)}
        {!isLast && ","}
      </span>
    );
  if (typeof value === "number")
    return (
      <span className="text-blue-600 dark:text-blue-400">
        {value}
        {!isLast && ","}
      </span>
    );
  if (typeof value === "string")
    return (
      <span className="text-green-700 dark:text-green-400">
        &quot;{value}&quot;{!isLast && ","}
      </span>
    );

  if (Array.isArray(value)) {
    if (value.length === 0)
      return (
        <span>
          {"[]"}
          {!isLast && ","}
        </span>
      );
    return (
      <span>
        {"["}
        {value.map((item, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: JSON array order is deterministic
          <div key={`${path}[${i}]`} style={{ paddingLeft: 16 }}>
            <JsonNode
              value={item}
              path={`${path}[${i}]`}
              indent={indent + 1}
              isLast={i === value.length - 1}
            />
          </div>
        ))}
        {"]"}
        {!isLast && ","}
      </span>
    );
  }

  if (typeof value === "object" && value !== null) {
    const entries = Object.entries(value as Record<string, unknown>);
    if (entries.length === 0)
      return (
        <span>
          {"{}"}
          {!isLast && ","}
        </span>
      );

    return (
      <span>
        {"{"}
        {entries.map(([key, val], i) => {
          const childPath = path ? `${path}.${key}` : key;
          return (
            <div key={key} style={{ paddingLeft: 16 }}>
              <span className="text-gray-700 dark:text-gray-300">
                &quot;{key}&quot;
              </span>
              {": "}
              <JsonNode
                value={val}
                path={childPath}
                indent={indent + 1}
                isLast={i === entries.length - 1}
              />
            </div>
          );
        })}
        {"}"}
        {!isLast && ","}
      </span>
    );
  }

  return (
    <span>
      {String(value)}
      {!isLast && ","}
    </span>
  );
}

// ─── Constants for Provenance Table ───

const TRANSFORM_COLORS: Record<string, string> = {
  direct:
    "bg-green-100 text-green-800 dark:bg-green-900/30 dark:text-green-300",
  rename: "bg-sky-100 text-sky-800 dark:bg-sky-900/30 dark:text-sky-300",
  convert:
    "bg-violet-100 text-violet-800 dark:bg-violet-900/30 dark:text-violet-300",
  extract:
    "bg-amber-100 text-amber-800 dark:bg-amber-900/30 dark:text-amber-300",
  fallback:
    "bg-orange-100 text-orange-800 dark:bg-orange-900/30 dark:text-orange-300",
  container: "bg-teal-100 text-teal-800 dark:bg-teal-900/30 dark:text-teal-300",
  generated: "bg-red-100 text-red-800 dark:bg-red-900/30 dark:text-red-300",
};

const TRANSFORM_TEXT_COLORS: Record<string, string> = {
  direct: "text-green-700 dark:text-green-400",
  rename: "text-sky-700 dark:text-sky-400",
  convert: "text-violet-700 dark:text-violet-400",
  extract: "text-amber-700 dark:text-amber-400",
  fallback: "text-orange-600 dark:text-orange-400",
  container: "text-teal-600 dark:text-teal-400",
  generated: "text-red-600 dark:text-red-400",
};

/** Hierarchical provenance tree-table for field origin tracing */
export function ProvenanceTable({
  data,
  fieldOrigins,
  maxHeight,
}: {
  data: Record<string, unknown>;
  fieldOrigins: Record<string, FieldOrigin>;
  maxHeight?: number;
}) {
  const { t } = useTranslation();
  const [sort, setSort] = useState<ProvenanceSort>(null);
  const toggleSort = (key: ProvenanceSortKey) =>
    setSort((prev) => (prev?.key === key ? (prev.dir === "asc" ? { key, dir: "desc" } : null) : { key, dir: "asc" }));
  const allRows = useMemo(
    () => buildSortedProvenanceRows(data, fieldOrigins, sort, t),
    [data, fieldOrigins, sort, t],
  );
  const [expanded, setExpanded] = useState<Set<string>>(new Set());

  const toggleExpand = useCallback(
    (path: string) => {
      setExpanded((prev) => {
        const next = new Set(prev);
        if (next.has(path)) {
          // Collapse: also collapse all descendants
          next.delete(path);
          for (const row of allRows) {
            if (isDescendant(row.path, path)) next.delete(row.path);
          }
        } else {
          next.add(path);
        }
        return next;
      });
    },
    [allRows],
  );

  const visibleRows = useMemo(() => {
    return allRows.filter((row) => {
      if (row.depth === 0) return true;
      // Walk up: every ancestor with children must be expanded
      for (const other of allRows) {
        if (
          other.hasChildren &&
          isDescendant(row.path, other.path) &&
          !expanded.has(other.path)
        ) {
          return false;
        }
      }
      return true;
    });
  }, [allRows, expanded]);

  return (
    <div
      className="overflow-auto border border-gray-200 dark:border-gray-700 rounded-md"
      style={{ maxHeight: maxHeight ?? 500 }}
    >
      <table className="w-full text-xs border-collapse">
        <thead className="sticky top-0 z-10">
          <tr className="bg-gray-100 dark:bg-gray-800 text-gray-600 dark:text-gray-300">
            {(
              [
                ["path", t("proxy.debug.originTablePath")],
                ["value", t("proxy.debug.originTableValue")],
                ["transform", t("proxy.debug.originTableTransform")],
                ["source", t("proxy.debug.originTableSource")],
              ] as const
            ).map(([key, label]) => {
              const active = sort?.key === key;
              return (
                <th
                  key={key}
                  aria-sort={active ? (sort.dir === "asc" ? "ascending" : "descending") : "none"}
                  tabIndex={0}
                  onClick={() => toggleSort(key)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      toggleSort(key);
                    }
                  }}
                  className="text-left px-2 py-1.5 font-semibold border-b border-gray-200 dark:border-gray-700 whitespace-nowrap cursor-pointer select-none hover:text-gray-900 dark:hover:text-gray-100"
                >
                  <span className="inline-flex items-center gap-1">
                    {label}
                    {active && sort.dir === "asc" ? (
                      <ChevronUp className="h-3 w-3" />
                    ) : active && sort.dir === "desc" ? (
                      <ChevronDown className="h-3 w-3" />
                    ) : (
                      <ChevronsUpDown className="h-3 w-3 opacity-40" />
                    )}
                  </span>
                </th>
              );
            })}
          </tr>
        </thead>
        <tbody>
          {visibleRows.map((row) => {
            const isExpanded = expanded.has(row.path);
            const transformColor = row.origin
              ? (TRANSFORM_TEXT_COLORS[row.origin.transform] ?? "")
              : "";
            const transformBgColor = row.origin
              ? (TRANSFORM_COLORS[row.origin.transform] ?? "")
              : "";

            return (
              <tr
                key={row.path}
                className="border-b border-gray-100 dark:border-gray-800 hover:bg-gray-50 dark:hover:bg-gray-800/50"
              >
                <td className="px-2 py-1 font-mono whitespace-nowrap align-top">
                  <span style={{ paddingLeft: row.depth * 16 }}>
                    {row.hasChildren ? (
                      <button
                        type="button"
                        className="inline-flex items-center gap-0.5 cursor-pointer"
                        onClick={() => toggleExpand(row.path)}
                      >
                        <span className="w-3.5 text-gray-400 text-[10px] select-none">
                          {isExpanded ? "▼" : "▶"}
                        </span>
                        <span
                          className={
                            transformColor || "text-gray-700 dark:text-gray-300"
                          }
                        >
                          {row.key}
                        </span>
                      </button>
                    ) : (
                      <span className="inline-flex items-center gap-0.5">
                        <span className="w-3.5" />
                        <span
                          className={
                            transformColor || "text-gray-700 dark:text-gray-300"
                          }
                        >
                          {row.key}
                        </span>
                      </span>
                    )}
                  </span>
                </td>
                <td className="px-2 py-1 font-mono max-w-[200px] truncate align-top">
                  <span
                    className={
                      typeof row.value === "string"
                        ? "text-green-700 dark:text-green-400"
                        : typeof row.value === "number"
                          ? "text-blue-700 dark:text-blue-400"
                          : typeof row.value === "boolean"
                            ? "text-purple-700 dark:text-purple-400"
                            : row.value === null
                              ? "text-gray-400"
                              : "text-gray-500 dark:text-gray-400"
                    }
                    title={
                      typeof row.value === "string" ||
                      typeof row.value === "number" ||
                      typeof row.value === "boolean"
                        ? String(row.value)
                        : undefined
                    }
                  >
                    {formatCellValue(row.value, t)}
                  </span>
                </td>
                <td className="px-2 py-1 whitespace-nowrap align-top">
                  {row.origin && (
                    <span
                      className={`px-1.5 py-0.5 rounded text-[10px] font-semibold ${transformBgColor}`}
                    >
                      {t(`proxy.debug.originTransform.${row.origin.transform}`)}
                    </span>
                  )}
                </td>
                <td className="px-2 py-1 text-gray-600 dark:text-gray-400 align-top max-w-[300px]">
                  <span className="break-words">
                    {getSourceDescription(row.origin, t)}
                  </span>
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
