import type { TableColumn } from "./Table.types";
import { getNestedValue } from "./TableRows";

const collator = new Intl.Collator(undefined, {
  numeric: true,
  sensitivity: "base",
});

export function compareText(left: unknown, right: unknown): number {
  return collator.compare(String(left ?? ""), String(right ?? ""));
}

export function compareNumber(left: unknown, right: unknown): number {
  const leftNumber = Number(left);
  const rightNumber = Number(right);
  return (
    (Number.isFinite(leftNumber) ? leftNumber : 0) -
    (Number.isFinite(rightNumber) ? rightNumber : 0)
  );
}

export function compareDate(left: unknown, right: unknown): number {
  const leftTime = new Date(String(left ?? "")).valueOf();
  const rightTime = new Date(String(right ?? "")).valueOf();
  return (
    (Number.isNaN(leftTime) ? 0 : leftTime) -
    (Number.isNaN(rightTime) ? 0 : rightTime)
  );
}

export function compareValues(left: unknown, right: unknown): number {
  if (
    (typeof left === "number" || typeof left === "boolean") &&
    (typeof right === "number" || typeof right === "boolean")
  ) {
    return compareNumber(left, right);
  }
  return compareText(left, right);
}

export function resolveColumnSorter<T>(
  col: TableColumn<T>,
): ((left: T, right: T) => number) | undefined {
  if (typeof col.sorter === "function") return col.sorter;
  if (col.sorter === true) {
    const path = col.dataIndex ?? col.key;
    return (left, right) =>
      compareValues(
        getNestedValue(left as Record<string, unknown>, path),
        getNestedValue(right as Record<string, unknown>, path),
      );
  }
  return undefined;
}
