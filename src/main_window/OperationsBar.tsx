import { useLayoutEffect, useRef, useState } from "react";

import { commands } from "../lib/bindings";
import type { OperationState } from "../lib/bindings";
import { safe } from "../lib/ipc";
import { useFormatBytes } from "../lib/size";
import { visibleName } from "../lib/bidi";
import { IconClose } from "./modals/primitives";
import {
  formatProgress,
  isFinished,
  formatProgressShort,
  progressBarAria,
  progressFraction,
} from "./operationProgress";
import styles from "./OperationsBar.module.scss";

// The narrowest an operation gets before the rest fold into "+N".
const MIN_CHIP_WIDTH = 220;
const MORE_WIDTH = 48;

const foreground = (id: number) => safe(commands.foregroundOperation(id));

function OperationChip({ op, muted }: { op: OperationState; muted: boolean }) {
  const formatSize = useFormatBytes();
  const waiting = op.status === "waiting_for_input" && op.issue != null;
  const failed = op.status === "failed";
  const progressing = op.status === "scanning" || op.status === "running";

  const detail = waiting
    ? visibleName(op.issue!.message)
    : failed
      ? `Failed${op.error ? `: ${op.error}` : ""}`
      : op.description;
  const title = [
    op.description,
    waiting
      ? visibleName(op.issue!.detail ?? "")
      : formatProgress(op, formatSize),
  ]
    .filter(Boolean)
    .join("\n");

  return (
    <div
      className={`${styles.chip} ${waiting ? styles.waiting : ""} ${failed ? styles.failed : ""} ${muted ? styles.muted : ""}`}
      title={title}
    >
      <button
        className={styles.body}
        tabIndex={-1}
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => foreground(op.id)}
      >
        {(waiting || failed) && (
          <span className={styles.mark} aria-hidden>
            ●
          </span>
        )}
        <span className={styles.kind}>{op.kind}</span>
        <span className={styles.detail}>{detail}</span>
        {progressing && (
          <span className={styles.progress}>
            <span
              className={styles.track}
              {...progressBarAria(op, formatSize, `${op.kind} progress`)}
            >
              <span
                className={styles.fill}
                style={{ width: `${progressFraction(op) * 100}%` }}
              />
            </span>
            <span className={styles.amount}>{formatProgressShort(op)}</span>
          </span>
        )}
        {op.status === "completed" && (
          <span className={styles.done}>Completed</span>
        )}
        {op.status === "cancelled" && (
          <span className={styles.ended}>Cancelled</span>
        )}
      </button>
      {isFinished(op) && (
        <button
          className={styles.dismiss}
          tabIndex={-1}
          aria-label="Dismiss"
          title="Dismiss"
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => safe(commands.dismissOperation(op.id))}
        >
          <IconClose />
        </button>
      )}
    </div>
  );
}

/// The session's operations, side by side in the bar's order; while one is
/// in the progress dialog, the others are muted. They are shown, not
/// operated: a click, or Show Next Operation, brings one to the dialog. Only
/// a finished one can be dismissed from here. Hidden while the dialog holds
/// the only one.
export default function OperationsBar({
  operations,
  foregroundOperationId,
}: {
  operations: Record<string, OperationState>;
  foregroundOperationId?: number;
}) {
  const chipsRef = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(Infinity);

  const ops = Object.values(operations).sort((a, b) => a.position - b.position);

  const any = ops.some((op) => op.id !== foregroundOperationId);
  useLayoutEffect(() => {
    const el = chipsRef.current;
    if (!el) return;
    const observer = new ResizeObserver(() => setWidth(el.clientWidth));
    observer.observe(el);
    setWidth(el.clientWidth);
    return () => observer.disconnect();
  }, [any]);

  if (!any) return null;

  const fits =
    ops.length * MIN_CHIP_WIDTH <= width
      ? ops.length
      : Math.max(1, Math.floor((width - MORE_WIDTH) / MIN_CHIP_WIDTH));
  const shown = ops.slice(0, fits);
  const folded = ops.slice(fits);

  const announcement = ops
    .filter((op) => op.id !== foregroundOperationId)
    .map((op) =>
      op.status === "waiting_for_input" && op.issue
        ? `${op.kind}: ${visibleName(op.issue.message)}`
        : op.status === "failed"
          ? `${op.kind} failed${op.error ? `: ${op.error}` : ""}`
          : null,
    )
    .filter(Boolean)
    .join(". ");

  return (
    <div className={styles.bar} role="region" aria-label="Operations">
      <div className={styles.chips} ref={chipsRef}>
        {shown.map((op) => (
          <OperationChip
            key={op.id}
            op={op}
            muted={
              foregroundOperationId != null && op.id !== foregroundOperationId
            }
          />
        ))}
        {folded.length > 0 && (
          <button
            className={`${styles.chip} ${styles.more}`}
            tabIndex={-1}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => foreground(folded[0].id)}
            title={folded.map((op) => op.description).join("\n")}
          >
            +{folded.length}
          </button>
        )}
      </div>
      <div className="sr-only" aria-live="polite">
        {announcement}
      </div>
    </div>
  );
}
