import { useState, useCallback, useRef, useEffect } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { DropdownMenu } from "../lib/menus";

import { commands } from "../lib/bindings";
import type { IssueAction, OperationState } from "../lib/bindings";
import { safe } from "../lib/ipc";
import { useFormatBytes } from "../lib/size";
import {
  ACTION_LABELS,
  OVERWRITE_VARIANTS,
  actionKey,
  actionLabel,
} from "./issueActions";
import {
  formatProgress,
  isActive,
  isFinished,
  progressBarAria,
  progressFraction,
} from "./operationProgress";
import styles from "./OperationProgressModal.module.scss";
import menuStyles from "./Menu.module.scss";
import {
  DialogShell,
  DialogHeader,
  DialogBody,
  DialogFooter,
  IconChevronDown,
} from "./modals/primitives";
import { visibleName } from "../lib/bidi";

function formatDuration(seconds: number): string {
  if (seconds < 60) return `${Math.round(seconds)}s`;
  if (seconds < 3600) {
    const m = Math.floor(seconds / 60);
    const s = Math.round(seconds % 60);
    return `${m}m ${s}s`;
  }
  const h = Math.floor(seconds / 3600);
  const m = Math.round((seconds % 3600) / 60);
  return `${h}h ${m}m`;
}

/** Track transfer speed via a rolling window of bytes_done samples. */
function useTransferSpeed(bytesDone: number, totalBytes: number | null) {
  const samplesRef = useRef<{ time: number; bytes: number }[]>([]);
  const [speed, setSpeed] = useState<number | null>(null);
  const [eta, setEta] = useState<string | null>(null);

  useEffect(() => {
    const now = Date.now();
    const samples = samplesRef.current;
    samples.push({ time: now, bytes: bytesDone });

    // Keep a 5-second rolling window
    const cutoff = now - 5000;
    while (samples.length > 1 && samples[0].time < cutoff) {
      samples.shift();
    }

    if (samples.length >= 2) {
      const first = samples[0];
      const elapsed = (now - first.time) / 1000;
      if (elapsed > 0.5) {
        const bytesPerSec = (bytesDone - first.bytes) / elapsed;
        setSpeed(bytesPerSec);
        if (totalBytes !== null && totalBytes > bytesDone && bytesPerSec > 0) {
          setEta(formatDuration((totalBytes - bytesDone) / bytesPerSec));
        } else {
          setEta(null);
        }
      }
    }
  }, [bytesDone, totalBytes]);

  return { speed, eta };
}

function TransferSpeedInfo({ op }: { op: OperationState }) {
  const formatSize = useFormatBytes();
  const { speed, eta } = useTransferSpeed(op.bytes_done, op.total_bytes);
  if (speed === null || op.status !== "running") return null;

  return (
    <span className={styles.speedInfo}>
      {formatSize(speed)}/s{eta ? ` — ${eta} remaining` : ""}
    </span>
  );
}

function IssueResolution({
  op,
  applyToAll,
  setApplyToAll,
  shiftHeld,
  resolve,
}: {
  op: OperationState;
  applyToAll: boolean;
  setApplyToAll: (value: boolean) => void;
  shiftHeld: boolean;
  resolve: (action: IssueAction, all: boolean) => void;
}) {
  const issue = op.issue!;
  const variants = issue.actions.filter((a) => OVERWRITE_VARIANTS.includes(a));
  const primary = issue.actions.filter((a) => !OVERWRITE_VARIANTS.includes(a));

  const actionButton = (action: IssueAction, i: number) => {
    const key = actionKey(action, issue.kind);
    return (
      <button
        key={action}
        autoFocus={i === 0}
        onClick={(e) => resolve(action, e.shiftKey)}
        // Whether a click from Enter carries Shift varies by engine.
        onKeyDown={(e) => {
          if (e.key === "Enter" && e.shiftKey) {
            e.preventDefault();
            resolve(action, true);
          }
        }}
        aria-keyshortcuts={key.toUpperCase()}
      >
        <Mnemonic label={actionLabel(action, issue.kind)} letter={key} />
      </button>
    );
  };

  return (
    <div className={styles.issueResolution}>
      <span className={`${styles.issueMessage} selectable`}>
        {visibleName(issue.message)}
      </span>
      {issue.detail != null && (
        <details className={`${styles.issueDetail} selectable`}>
          <summary>Details</summary>
          {visibleName(issue.detail)}
        </details>
      )}
      <div className={styles.issueActions}>
        {primary.map((action, i) =>
          action === "overwrite" && variants.length > 0 ? (
            <span key={action} className={styles.splitButton}>
              {actionButton(action, i)}
              <DropdownMenu.Root>
                <DropdownMenu.Trigger asChild>
                  <button
                    className={styles.splitMenuButton}
                    aria-label="More overwrite options"
                    title="More overwrite options"
                  >
                    <IconChevronDown />
                  </button>
                </DropdownMenu.Trigger>
                <DropdownMenu.Portal>
                  <DropdownMenu.Content
                    className={menuStyles.content}
                    align="end"
                    sideOffset={4}
                    loop
                    // Radix's own default: back to the chevron, in the
                    // dialog.
                    onCloseAutoFocus={() => {}}
                  >
                    {variants.map((variant) => (
                      <DropdownMenu.Item
                        key={variant}
                        className={menuStyles.item}
                        onSelect={() => resolve(variant, shiftHeld)}
                        aria-keyshortcuts={actionKey(
                          variant,
                          issue.kind,
                        ).toUpperCase()}
                      >
                        {ACTION_LABELS[variant]}
                        <span className={menuStyles.shortcut}>
                          {actionKey(variant, issue.kind).toUpperCase()}
                        </span>
                      </DropdownMenu.Item>
                    ))}
                  </DropdownMenu.Content>
                </DropdownMenu.Portal>
              </DropdownMenu.Root>
            </span>
          ) : (
            actionButton(action, i)
          ),
        )}
        <label
          className={`${styles.applyToAll} ${shiftHeld ? styles.armed : ""}`}
          title="Answer the same for all similar issues"
        >
          <input
            type="checkbox"
            checked={applyToAll || shiftHeld}
            onChange={(e) => setApplyToAll(e.target.checked)}
            aria-keyshortcuts="Shift"
          />
          Apply to all
          <KeyHint>Shift</KeyHint>
        </label>
      </div>
    </div>
  );
}

const preventAutoFocus = (e: Event) => e.preventDefault();

/// The progress dialog of `op`. `onNext` shows the next operation, when
/// there are others; `nextShortcut` is its key.
export function OperationProgressModal({
  op,
  onNext,
  nextShortcut,
}: {
  op: OperationState;
  onNext?: () => void;
  nextShortcut: string | null;
}) {
  const formatSize = useFormatBytes();
  const active = isActive(op);
  const issue = op.status === "waiting_for_input" ? op.issue : null;
  // Esc cancels, after asking: the question's Cancel Operation has focus,
  // so Esc, Enter is the reflex for a runaway one.
  const [confirmingCancel, setConfirmingCancel] = useState(false);
  const confirming = active && confirmingCancel;
  // Kept across the operation's issues, as the checkbox stays put.
  const [applyToAll, setApplyToAll] = useState(false);

  const backgroundOp = useCallback(() => {
    safe(commands.backgroundOperation(op.id));
  }, [op.id]);

  const cancelOp = useCallback(() => {
    safe(commands.cancelOperation(op.id));
  }, [op.id]);

  // With Shift, an answer is for all similar issues, whatever the checkbox
  // says; the operation never applies a Retry beyond this attempt.
  const resolve = useCallback(
    (action: IssueAction, all: boolean) => {
      if (!issue) return;
      safe(
        commands.resolveIssue(op.id, issue.issue_id, action, all || applyToAll),
      );
    },
    [op.id, issue, applyToAll],
  );

  // Holding Shift lights up Apply to all, as the sort menu lights up
  // Reverse. On the window, so a release anywhere in the dialog or its menu
  // is caught.
  const [shiftHeld, setShiftHeld] = useState(false);
  const asking = issue != null;
  useEffect(() => {
    if (!asking) return;
    const sync = (e: KeyboardEvent) => setShiftHeld(e.shiftKey);
    const release = () => setShiftHeld(false);
    window.addEventListener("keydown", sync, true);
    window.addEventListener("keyup", sync, true);
    window.addEventListener("blur", release);
    return () => {
      window.removeEventListener("keydown", sync, true);
      window.removeEventListener("keyup", sync, true);
      window.removeEventListener("blur", release);
      setShiftHeld(false);
    };
  }, [asking]);

  // Bare letters: the dialog has no text field for them to type into.
  const letterKeys: Record<string, (shift: boolean) => void> = {};
  if (issue) {
    for (const action of issue.actions) {
      letterKeys[actionKey(action, issue.kind)] = (shift) =>
        resolve(action, shift);
    }
  }
  if (active) {
    letterKeys.b = backgroundOp;
  }
  if (confirming) {
    for (const key of Object.keys(letterKeys)) {
      if (key !== "b") delete letterKeys[key];
    }
  }

  const fraction = progressFraction(op);
  const progress = formatProgress(op, formatSize);

  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open) backgroundOp();
      }}
    >
      <Dialog.Portal>
        <Dialog.Content
          className={styles.content}
          onCloseAutoFocus={preventAutoFocus}
          onEscapeKeyDown={(e) => {
            if (!active) return;
            e.preventDefault();
            setConfirmingCancel(!confirming);
          }}
          // Keys from the overwrite menu bubble here too, so its letters
          // answer from inside it.
          onKeyDown={(e) => {
            if (e.ctrlKey || e.metaKey || e.repeat) return;
            // Alt+letter as well, the mnemonic's own chord on Windows and
            // Linux; by key position, as macOS's Option changes the letter.
            const letter = e.altKey
              ? e.code.replace(/^Key/, "").toLowerCase()
              : e.key.toLowerCase();
            const run = letterKeys[letter];
            if (run) {
              // Keybindings listen on the window, and fire under this
              // dialog: a letter answered here stops short of them.
              e.preventDefault();
              e.stopPropagation();
              run(e.shiftKey);
            }
          }}
        >
          <DialogShell>
            <DialogHeader
              title={
                <span className={styles.titleRow}>
                  <span className={styles.kind}>{op.kind}</span>
                  <span className={`${styles.description} selectable`}>
                    {op.description}
                  </span>
                </span>
              }
            />

            <DialogBody>
              {issue ? (
                <IssueResolution
                  op={op}
                  applyToAll={applyToAll}
                  setApplyToAll={setApplyToAll}
                  shiftHeld={shiftHeld}
                  resolve={resolve}
                />
              ) : (
                <>
                  {(op.status === "scanning" || op.status === "running") && (
                    <>
                      <div
                        className={styles.progressBar}
                        {...progressBarAria(op, formatSize, "Progress")}
                      >
                        <div
                          className={styles.progressFill}
                          style={{ width: `${fraction * 100}%` }}
                        />
                      </div>
                      <div className={styles.progressInfo}>
                        <span className={styles.progressText}>{progress}</span>
                        <TransferSpeedInfo op={op} />
                        {op.current_item && (
                          <span
                            className={`${styles.currentItem} selectable`}
                            title={visibleName(op.current_item)}
                          >
                            {visibleName(op.current_item)}
                          </span>
                        )}
                      </div>
                    </>
                  )}
                  {op.status === "completed" && (
                    <div className={`${styles.status} ${styles.statusDone}`}>
                      Completed
                    </div>
                  )}
                  {op.status === "failed" && (
                    <div
                      className={`${styles.status} ${styles.statusFailed} selectable`}
                      role="alert"
                    >
                      Failed{op.error ? `: ${op.error}` : ""}
                    </div>
                  )}
                  {op.status === "cancelled" && (
                    <div
                      className={`${styles.status} ${styles.statusCancelled}`}
                    >
                      Cancelled
                    </div>
                  )}
                </>
              )}
            </DialogBody>

            {confirming ? (
              <DialogFooter
                start={
                  <span className={styles.confirmText}>
                    Cancel this operation?
                  </span>
                }
              >
                <button
                  onClick={() => setConfirmingCancel(false)}
                  aria-keyshortcuts="Escape"
                >
                  Keep Running
                </button>
                <button className="suggested" autoFocus onClick={cancelOp}>
                  Cancel Operation
                </button>
              </DialogFooter>
            ) : (
              <DialogFooter
                start={
                  onNext && (
                    <button
                      onClick={onNext}
                      aria-keyshortcuts={nextShortcut ?? undefined}
                    >
                      Next Operation
                      {nextShortcut && <KeyHint>{nextShortcut}</KeyHint>}
                    </button>
                  )
                }
              >
                {active && (
                  <>
                    <button
                      // Without a prompt to answer, Enter puts it away.
                      autoFocus={!issue}
                      onClick={backgroundOp}
                      aria-keyshortcuts="B Alt+B"
                    >
                      Background
                      <KeyHint>B</KeyHint>
                    </button>
                    <button onClick={cancelOp} aria-keyshortcuts="Escape">
                      Cancel Operation
                    </button>
                  </>
                )}
                {isFinished(op) && (
                  <button
                    autoFocus
                    onClick={() => safe(commands.dismissOperation(op.id))}
                  >
                    Close
                  </button>
                )}
              </DialogFooter>
            )}
          </DialogShell>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/// `label` with the first `letter` in it underlined: the key that presses
/// it.
function Mnemonic({ label, letter }: { label: string; letter: string }) {
  const at = label.toLowerCase().indexOf(letter);
  if (at < 0) return <>{label}</>;
  return (
    <>
      {label.slice(0, at)}
      <span className={styles.mnemonic}>{label[at]}</span>
      {label.slice(at + 1)}
    </>
  );
}

function KeyHint({ children }: { children: string }) {
  return (
    <kbd className={styles.keyHint} aria-hidden>
      {children}
    </kbd>
  );
}
