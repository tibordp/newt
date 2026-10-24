import type { OperationState } from "../lib/bindings";
import { formatBytes } from "../lib/size";

export function isActive(op: OperationState): boolean {
  return (
    op.status === "scanning" ||
    op.status === "running" ||
    op.status === "waiting_for_input"
  );
}

export function isFinished(op: OperationState): boolean {
  return (
    op.status === "completed" ||
    op.status === "failed" ||
    op.status === "cancelled"
  );
}

export function progressFraction(op: OperationState): number {
  if (op.status === "scanning") return 0;
  if (op.total_bytes !== null && op.total_bytes > 0) {
    return op.bytes_done / op.total_bytes;
  }
  if (op.total_items !== null && op.total_items > 0) {
    return op.items_done / op.total_items;
  }
  return 0;
}

export function formatProgress(
  op: OperationState,
  formatSize: (bytes: number) => string = (b) => formatBytes(b),
): string {
  if (op.status === "scanning") {
    if (op.scanning_items !== null && op.scanning_items > 0) {
      const parts = [`${op.scanning_items} items`];
      if (op.scanning_bytes !== null && op.scanning_bytes > 0) {
        parts.push(formatSize(op.scanning_bytes));
      }
      return `Scanning... ${parts.join(", ")}`;
    }
    return "Scanning...";
  }
  if (op.total_bytes !== null && op.total_bytes > 0) {
    const pct = Math.round((op.bytes_done / op.total_bytes) * 100);
    return `${pct}% (${formatSize(op.bytes_done)} / ${formatSize(op.total_bytes)})`;
  }
  if (op.total_items !== null && op.total_items > 0) {
    return `${op.items_done}/${op.total_items}`;
  }
  return "";
}

/** The short form of `formatProgress`, for the operations bar. */
export function formatProgressShort(op: OperationState): string {
  if (op.status === "scanning") return "Scanning…";
  if (op.total_bytes !== null && op.total_bytes > 0) {
    return `${Math.floor((op.bytes_done / op.total_bytes) * 100)}%`;
  }
  if (op.total_items !== null && op.total_items > 0) {
    return `${op.items_done}/${op.total_items}`;
  }
  return "";
}

export function progressBarAria(
  op: OperationState,
  formatSize: (bytes: number) => string,
  label: string,
) {
  const determinate =
    op.status !== "scanning" &&
    ((op.total_bytes ?? 0) > 0 || (op.total_items ?? 0) > 0);
  return {
    role: "progressbar",
    "aria-label": label,
    "aria-valuemin": 0,
    "aria-valuemax": 100,
    "aria-valuenow": determinate
      ? Math.round(progressFraction(op) * 100)
      : undefined,
    "aria-valuetext": formatProgress(op, formatSize) || undefined,
  } as const;
}
