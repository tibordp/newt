import { useId, useMemo, useState } from "react";

import { visibleName } from "../../../lib/bidi";
import type {
  CommandPreview,
  PaneHandle,
  PreviewTarget,
} from "../../../lib/bindings";
import { PreferencesState, UserCommandEntry } from "../../../lib/preferences";
import { CheckboxField, Segmented } from "../primitives";
import {
  detectConflicts,
  KeyCaptureInput,
  whenLabel,
} from "../settings/keybindingHelpers";
import { CommandLineField } from "./CommandLineField";
import styles from "./CommandForm.module.scss";
import { OFFERED_FOR } from "./template";

const RUNS_IN = [
  { value: "terminal", label: "Terminal" },
  { value: "background", label: "Background" },
] as const;

/// What a user command is made of, editable. `onChange` says whether the
/// change is complete in itself, rather than a letter typed into a field.
export function CommandForm({
  value,
  index,
  onChange,
  onShortcutAsked,
  preferences,
  paneHandle,
  preview,
  target,
  offeredHere,
  autoFocus,
}: {
  value: UserCommandEntry;
  /// Its place among the user commands, or null for one not among them.
  index: number | null;
  onChange: (value: UserCommandEntry, whole: boolean) => void;
  /// Whether a shortcut waits for the user to say if it may be taken from
  /// another command.
  onShortcutAsked?: (asked: boolean) => void;
  preferences: PreferencesState | null;
  paneHandle: PaneHandle;
  preview: CommandPreview | undefined;
  target: PreviewTarget | undefined;
  offeredHere: boolean;
  autoFocus?: "title" | "run";
}) {
  const id = useId();
  const ofKind = value.terminal
    ? ({
        field: "keep_terminal_open",
        label: "Keep terminal open",
      } as const)
    : ({ field: "silent", label: "Run silently" } as const);

  return (
    <div className={styles.form}>
      <div className={styles.row}>
        <div className={styles.grow}>
          <label className={styles.label} htmlFor={`${id}-title`}>
            Title
          </label>
          <input
            id={`${id}-title`}
            type="text"
            value={value.title}
            autoFocus={autoFocus === "title"}
            onChange={(e) =>
              onChange({ ...value, title: e.target.value }, false)
            }
          />
        </div>
        <Shortcut
          value={value.key ?? ""}
          index={index}
          onChange={(key) => onChange({ ...value, key: key || null }, true)}
          onAsked={onShortcutAsked}
          preferences={preferences}
          problemId={`${id}-shortcut`}
        />
      </div>
      <CommandLineField
        value={value.run}
        onChange={(run) => onChange({ ...value, run }, false)}
        paneHandle={paneHandle}
        autoFocus={autoFocus === "run"}
        describedBy={`${id}-preview`}
      />
      <Preview
        id={`${id}-preview`}
        run={value.run}
        preview={preview}
        target={target}
        offeredHere={offeredHere}
      />
      <div className={styles.choices}>
        <div>
          <span className={styles.label} id={`${id}-runs-in`}>
            Run in
          </span>
          <Segmented
            options={RUNS_IN}
            value={value.terminal ? "terminal" : "background"}
            onChange={(where) =>
              onChange({ ...value, terminal: where === "terminal" }, true)
            }
            labelledBy={`${id}-runs-in`}
          />
          <div className={styles.dependent}>
            <CheckboxField
              label={ofKind.label}
              checked={!!value[ofKind.field]}
              onChange={(checked) =>
                onChange({ ...value, [ofKind.field]: checked }, true)
              }
            />
          </div>
        </div>
        <div>
          <span className={styles.label} id={`${id}-offered`}>
            Show in palette
          </span>
          <Segmented<string>
            options={OFFERED_FOR}
            value={value.applies_to || ""}
            onChange={(applies) =>
              onChange({ ...value, applies_to: applies || null }, true)
            }
            labelledBy={`${id}-offered`}
          />
        </div>
      </div>
    </div>
  );
}

/// The shortcut. One that already runs something else is taken only when
/// told to.
function Shortcut({
  value,
  index,
  onChange,
  onAsked,
  preferences,
  problemId,
}: {
  value: string;
  index: number | null;
  onChange: (key: string) => void;
  onAsked?: (asked: boolean) => void;
  preferences: PreferencesState | null;
  problemId: string;
}) {
  const [asked, setAskedState] = useState<string | null>(null);
  const setAsked = (key: string | null) => {
    setAskedState(key);
    onAsked?.(key !== null);
  };
  // Until the bindings say so.
  const [taken, setTaken] = useState<string | null>(null);
  const key = asked ?? value;

  const conflictsOf = useMemo(() => {
    const commands = new Map(preferences?.commands.map((c) => [c.id, c]));
    return (key: string) =>
      detectConflicts(
        key,
        // Where a user command's shortcut always applies
        // (`resolve_bindings`).
        "pane_focused",
        `user_command_${index ?? "new"}`,
        preferences?.bindings ?? [],
        commands,
      );
  }, [preferences, index]);

  const conflicts = key && key !== taken ? conflictsOf(key) : [];
  const holder = conflicts.find((c) => c.kind === "hard");

  return (
    <div className={styles.shortcut}>
      <span className={styles.label}>Shortcut</span>
      <KeyCaptureInput
        value={key}
        onChange={(next) => {
          setTaken(null);
          if (next && conflictsOf(next).some((c) => c.kind === "hard")) {
            setAsked(next);
          } else {
            setAsked(null);
            onChange(next);
          }
        }}
        size="regular"
        label="Shortcut"
        invalid={!!holder}
        describedBy={conflicts.length > 0 ? problemId : undefined}
      />
      {conflicts.length > 0 && (
        <div id={problemId} className={styles.shortcutProblem} role="status">
          {holder ? (
            <>
              <span>Already used by {holder.commandName}</span>
              <button
                type="button"
                className={styles.plainButton}
                onClick={() => {
                  setTaken(key);
                  setAsked(null);
                  onChange(key);
                }}
              >
                Replace
              </button>
              {asked !== null && (
                <button
                  type="button"
                  className={styles.plainButton}
                  onClick={() => setAsked(null)}
                >
                  Cancel
                </button>
              )}
            </>
          ) : (
            <span>
              Also used by{" "}
              {conflicts
                .map((c) => `${c.commandName} (${whenLabel(c.binding.when)})`)
                .join(", ")}
            </span>
          )}
        </div>
      )}
    </div>
  );
}

function targetLabel(target: PreviewTarget): string {
  if (target.count > 1) return `${target.count} selected items`;
  if (target.name === null) return "No file selected";
  const name = visibleName(target.name);
  return name;
}

const sentence = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);

/// The command as it would run on what is selected in the pane.
function Preview({
  id,
  run,
  preview,
  target,
  offeredHere,
}: {
  id: string;
  run: string;
  preview: CommandPreview | undefined;
  target: PreviewTarget | undefined;
  offeredHere: boolean;
}) {
  // The last one stays while the next is on its way.
  const [last, setLast] = useState(preview);
  if (preview && preview !== last) setLast(preview);
  const shown = preview ?? last;

  if (!run.trim() || !shown || !target) {
    return (
      <div id={id} className={styles.preview}>
        <div className={styles.previewCaption}>Preview</div>
      </div>
    );
  }
  return (
    <div id={id} className={styles.preview}>
      <div className={styles.previewCaption}>
        <span>
          {!shown.problem
            ? `Preview: ${targetLabel(target)}`
            : shown.problem.mistake
              ? "Template error"
              : "Preview not available"}
        </span>
        {!offeredHere && <span>Hidden in palette for this selection</span>}
      </div>
      {shown.problem ? (
        <div
          className={`${shown.problem.mistake ? styles.mistake : styles.notHere} selectable`}
        >
          {sentence(shown.problem.message)}
        </div>
      ) : (
        <code className="selectable">
          {shown.parts.map((part, i) =>
            part.inserted ? (
              <span key={i} className={styles.inserted}>
                {visibleName(part.text)}
              </span>
            ) : (
              part.text
            ),
          )}
          {shown.truncated && "…"}
        </code>
      )}
      {shown.prompts.length > 0 && (
        <div className={styles.asks}>
          Prompts for: {shown.prompts.map((prompt) => prompt.label).join(", ")}
        </div>
      )}
      {shown.confirms.length > 0 && (
        <div className={styles.asks}>Confirms: {shown.confirms.join(", ")}</div>
      )}
    </div>
  );
}
