import { compareText } from "@acme/components";
import type { FieldOrigin } from "@acme/types";

const STEP_ICONS: Record<string, string> = {
  core: "🏗️",
  tls: "🔒",
  transport: "🔀",
  multiplex: "📡",
  dial: "📞",
  type: "🔧",
  unknown: "❓",
};

export interface ProvenanceRow {
  path: string;
  key: string;
  depth: number;
  value: unknown;
  origin?: FieldOrigin;
  hasChildren: boolean;
}

export type ProvenanceSortKey = "path" | "value" | "transform" | "source";
export type ProvenanceSort = {
  key: ProvenanceSortKey;
  dir: "asc" | "desc";
} | null;

type Translate = (
  key: string,
  opts?: string | Record<string, unknown>,
) => string;

function buildProvenanceRows(
  data: Record<string, unknown>,
  fieldOrigins: Record<string, FieldOrigin>,
  prefix: string,
  depth: number,
  compare?: (left: ProvenanceRow, right: ProvenanceRow) => number,
): ProvenanceRow[] {
  const entries: Array<{ row: ProvenanceRow; children: ProvenanceRow[] }> = [];
  for (const [key, val] of Object.entries(data)) {
    const path = prefix ? `${prefix}.${key}` : key;
    const origin = fieldOrigins[path];
    const isObj =
      val !== null && typeof val === "object" && !Array.isArray(val);
    const isArr = Array.isArray(val);
    const row: ProvenanceRow = {
      path,
      key,
      depth,
      value: val,
      origin,
      hasChildren:
        (isObj && Object.keys(val as object).length > 0) ||
        (isArr && (val as unknown[]).length > 0),
    };
    let children: ProvenanceRow[] = [];
    if (isObj) {
      children = buildProvenanceRows(
        val as Record<string, unknown>,
        fieldOrigins,
        path,
        depth + 1,
        compare,
      );
    } else if (isArr) {
      const items: Array<{ row: ProvenanceRow; children: ProvenanceRow[] }> =
        [];
      for (let i = 0; i < (val as unknown[]).length; i++) {
        const item = (val as unknown[])[i];
        const itemPath = `${path}[${i}]`;
        const itemOrigin = fieldOrigins[itemPath];
        if (item !== null && typeof item === "object" && !Array.isArray(item)) {
          items.push({
            row: {
              path: itemPath,
              key: `[${i}]`,
              depth: depth + 1,
              value: item,
              origin: itemOrigin,
              hasChildren: Object.keys(item as object).length > 0,
            },
            children: buildProvenanceRows(
              item as Record<string, unknown>,
              fieldOrigins,
              itemPath,
              depth + 2,
              compare,
            ),
          });
        }
      }
      if (compare) items.sort((left, right) => compare(left.row, right.row));
      children = items.flatMap((entry) => [entry.row, ...entry.children]);
    }
    entries.push({ row, children });
  }
  if (compare) entries.sort((left, right) => compare(left.row, right.row));
  return entries.flatMap((entry) => [entry.row, ...entry.children]);
}

export function buildSortedProvenanceRows(
  data: Record<string, unknown>,
  fieldOrigins: Record<string, FieldOrigin>,
  sort: ProvenanceSort,
  t: Translate,
): ProvenanceRow[] {
  const compare = sort
    ? (left: ProvenanceRow, right: ProvenanceRow) => {
        const valueOf = (row: ProvenanceRow) =>
          sort.key === "path"
            ? row.key
            : sort.key === "value"
              ? formatCellValue(row.value, t)
              : sort.key === "transform"
                ? row.origin
                  ? t(`proxy.debug.originTransform.${row.origin.transform}`)
                  : ""
                : getSourceDescription(row.origin, t);
        const diff = compareText(valueOf(left), valueOf(right));
        return sort.dir === "asc" ? diff : -diff;
      }
    : undefined;
  return buildProvenanceRows(data, fieldOrigins, "", 0, compare);
}

export function isDescendant(childPath: string, parentPath: string): boolean {
  return (
    childPath.startsWith(`${parentPath}.`) ||
    childPath.startsWith(`${parentPath}[`)
  );
}

export function formatCellValue(
  value: unknown,
  t: (key: string, opts?: Record<string, unknown>) => string,
): string {
  if (value === null) return "null";
  if (value === undefined) return "undefined";
  if (typeof value === "boolean") return String(value);
  if (typeof value === "number") return String(value);
  if (typeof value === "string") return JSON.stringify(value);
  if (Array.isArray(value))
    return t("proxy.debug.originTableJsonArray", { count: value.length });
  if (typeof value === "object") return t("proxy.debug.originTableJsonObject");
  return String(value);
}

export function getSourceDescription(
  origin: FieldOrigin | undefined,
  t: Translate,
): string {
  if (!origin) return "—";
  const icon = STEP_ICONS[origin.step] ?? "❓";
  const step = t(`proxy.debug.originStep.${origin.step}`);
  const parts: string[] = [`${icon} ${step}`];

  if (origin.transform === "container" && origin.sources) {
    parts.push(
      t("proxy.debug.originTableFromFields", {
        fields: origin.sources.join(", "),
      }) as string,
    );
  } else if (origin.sourceKey) {
    let src = `${t("proxy.debug.originSourceKey")}: .${origin.sourceKey}`;
    if (origin.sourceValue !== undefined) {
      const sv = JSON.stringify(origin.sourceValue);
      if (sv.length <= 40) src += ` = ${sv}`;
    }
    parts.push(src);
  }

  if (origin.reason && origin.reason !== "converter_internal") {
    parts.push(
      `💡 ${t(`proxy.debug.originReason.${origin.reason}`, origin.reason)}`,
    );
  }

  return parts.join(" · ");
}
