import { useEffect, useId, useMemo, useRef, useState } from "react";

import { commands as ipc, type PaneHandle } from "../../../lib/bindings";
import { safe } from "../../../lib/ipc";
import { PreferencesState, UserCommandEntry } from "../../../lib/preferences";
import { MainWindowState } from "../../types";
import { IconAdd, IconDelete, IconDuplicate, IconMove } from "../primitives";
import { CommandForm } from "../userCommands/CommandForm";
import { isOffered } from "../userCommands/offered";
import { STARTERS } from "../userCommands/starters";
import {
  commandName,
  complete,
  follow,
  sameCommand,
} from "../userCommands/template";
import { TemplateReference } from "../userCommands/TemplateReference";
import { useCommandList } from "../userCommands/useCommandList";
import { usePreviews } from "../userCommands/usePreviews";
import styles from "./CommandsEditor.module.scss";
import {
  ConflictMark,
  findBindingOverlaps,
  shortcutChips,
} from "./keybindingHelpers";

const BLANK: UserCommandEntry = { title: "", run: "", terminal: true };
const NONE: UserCommandEntry[] = [];

/// The command in the editor.
type Open = {
  /// Tells one from the next for the form's own state.
  id: number;
  /// Null until there is a command to save.
  index: number | null;
  /// What Revert goes back to; null for one made here.
  original: UserCommandEntry | null;
  saved: UserCommandEntry;
  draft: UserCommandEntry;
  focus?: "title" | "run";
};

/// The user commands: a list, and the picked one open beside it. What is
/// typed is saved on leaving a field, not at every letter — a shortcut runs
/// what is saved.
export function CommandsEditor({
  preferences,
  filter,
  state,
  paneHandle,
}: {
  preferences: PreferencesState | null;
  filter: string;
  state: MainWindowState | null;
  paneHandle: PaneHandle;
}) {
  const id = useId();
  const store = useCommandList(preferences?.user_commands ?? NONE);
  const { list } = store;
  const listbox = useRef<HTMLUListElement>(null);
  const nextId = useRef(0);

  const entryAt = (index: number): Open | null => {
    const entry = store.current()[index];
    if (!entry) return null;
    return {
      id: nextId.current++,
      index,
      original: entry,
      saved: entry,
      draft: entry,
    };
  };
  const [open, setOpenState] = useState<Open | null>(() => entryAt(0));
  const latest = useRef(open);
  const setOpen = (next: Open | null) => {
    latest.current = next;
    setOpenState(next);
  };
  const [deleted, setDeleted] = useState<{
    entry: UserCommandEntry;
    index: number;
  } | null>(null);

  const save = () => {
    const at = latest.current;
    if (!at || sameCommand(at.draft, at.saved)) return;
    if (at.index === null) {
      if (!at.draft.run.trim()) return;
      setOpen({ ...at, index: store.add(at.draft), saved: at.draft });
    } else {
      store.update(at.index, at.draft);
      setOpen({ ...at, saved: at.draft });
    }
  };

  // Closing the dialog, or going to another tab, is leaving the field too.
  const saveNow = useRef(save);
  saveNow.current = save;
  useEffect(() => () => saveNow.current(), []);

  const show = (index: number) => {
    save();
    setOpen(entryAt(index));
  };

  const start = (entry: UserCommandEntry, focus: Open["focus"]) => {
    save();
    setOpen({
      id: nextId.current++,
      index: null,
      original: null,
      saved: BLANK,
      draft: entry,
      focus,
    });
    // A starter is a command already.
    save();
  };

  const remove = () => {
    const at = latest.current;
    if (!at) return;
    if (at.index === null) {
      setOpen(entryAt(store.current().length - 1));
    } else {
      setDeleted({ entry: at.draft, index: at.index });
      store.remove(at.index);
      setOpen(entryAt(Math.min(at.index, store.current().length - 1)));
    }
    listbox.current?.focus();
  };

  const undoDelete = () => {
    if (!deleted) return;
    save();
    setOpen(entryAt(store.add(deleted.entry, deleted.index)));
    setDeleted(null);
    listbox.current?.focus();
  };

  const duplicate = () => {
    save();
    const at = latest.current;
    if (!at || at.index === null) return;
    const copy = {
      ...at.draft,
      title: `${commandName(at.draft)} copy`,
      key: null,
    };
    const index = store.add(copy, at.index + 1);
    setOpen({ ...entryAt(index)!, original: null, focus: "title" });
  };

  const move = (step: 1 | -1) => {
    save();
    const at = latest.current;
    if (!at || at.index === null) return;
    const to = at.index + step;
    if (to < 0 || to >= store.current().length) return;
    store.move(at.index, to);
    setOpen({ ...at, index: to });
  };

  // The list can change from outside: another window, or the file itself.
  useEffect(() => {
    const at = latest.current;
    if (!at) {
      if (list.length > 0) setOpen(entryAt(0));
      return;
    }
    if (at.index === null) return;
    const index = follow(list, at.index, at.saved);
    if (store.error !== null) {
      // What couldn't be written stays, to be tried again.
      setOpen({
        ...at,
        index,
        saved: index === null ? BLANK : list[index],
      });
    } else if (index === null) {
      setOpen(entryAt(Math.min(at.index, list.length - 1)));
    } else if (!sameCommand(list[index], at.saved)) {
      const untouched = sameCommand(at.draft, at.saved);
      setOpen({
        ...at,
        index,
        saved: list[index],
        draft: untouched ? list[index] : at.draft,
      });
    } else if (index !== at.index) {
      setOpen({ ...at, index });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [list]);

  const rowId = open ? `${id}-row-${open.index}` : undefined;
  useEffect(() => {
    if (rowId) {
      document.getElementById(rowId)?.scrollIntoView({ block: "nearest" });
    }
  }, [rowId]);

  const wanted = filter.trim().toLowerCase();
  const visible = list
    .map((_, i) => i)
    .filter((i) =>
      `${list[i].title}\n${list[i].run}`.toLowerCase().includes(wanted),
    );
  useEffect(() => {
    if (!wanted || visible.length === 0) return;
    const index = latest.current?.index;
    if (index == null || !visible.includes(index)) show(visible[0]);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [wanted]);

  const marks = usePreviews(
    paneHandle,
    list.map((entry) => entry.run),
  );
  const run = open?.draft.run ?? "";
  const previews = usePreviews(paneHandle, [run]);
  const preview = previews?.of.get(run);

  const overlaps = useMemo(() => {
    const names = new Map(preferences?.commands.map((c) => [c.id, c.name]));
    return findBindingOverlaps(
      preferences?.bindings ?? [],
      (id) => names.get(id) ?? id,
    );
  }, [preferences]);

  const onListKeyDown = (e: React.KeyboardEvent) => {
    const position = visible.indexOf(open?.index ?? -1);
    const go = (to: number) => {
      const index = visible[Math.max(0, Math.min(to, visible.length - 1))];
      if (index !== undefined && index !== open?.index) show(index);
    };
    switch (e.key) {
      case "ArrowDown":
      case "ArrowUp": {
        const step = e.key === "ArrowDown" ? 1 : -1;
        if (!e.altKey) go(position + step);
        else if (!wanted) move(step);
        break;
      }
      case "Home":
        go(0);
        break;
      case "End":
        go(visible.length - 1);
        break;
      case "Enter":
        document
          .getElementById(`${id}-editor`)
          ?.querySelector("textarea")
          ?.focus();
        break;
      case "Delete":
      case "Backspace":
        remove();
        break;
      default:
        return;
    }
    e.preventDefault();
    e.stopPropagation();
  };

  const unsaved = open !== null && open.index === null;
  const revertible =
    open?.original != null && !sameCommand(open.draft, open.original);
  const canMove = open?.index != null && !wanted;

  return (
    <div className={styles.workbench}>
      <div className={styles.listColumn}>
        <ul
          ref={listbox}
          className={styles.list}
          role="listbox"
          aria-label="Commands"
          tabIndex={open ? 0 : -1}
          aria-activedescendant={rowId}
          onKeyDown={onListKeyDown}
        >
          {visible.map((i) => {
            const isOpen = i === open?.index;
            const entry = isOpen ? open.draft : list[i];
            const problem = marks?.of.get(list[i].run)?.problem;
            const overlap = overlaps
              .get(`user_command_${i}`)
              ?.values()
              .next().value;
            return (
              <li
                key={i}
                id={`${id}-row-${i}`}
                role="option"
                aria-selected={isOpen}
                onClick={() => {
                  if (!isOpen) show(i);
                }}
              >
                <span
                  className={
                    entry.title.trim() ? styles.title : styles.untitled
                  }
                >
                  {commandName(entry) || "Untitled"}
                </span>
                {!entry.run.trim() ? (
                  <ConflictMark title="Command is empty" />
                ) : problem?.mistake ? (
                  <ConflictMark title={`Template error: ${problem.message}`} />
                ) : null}
                {entry.key && shortcutChips(entry.key)}
                {entry.key && overlap && <ConflictMark title={overlap} />}
              </li>
            );
          })}
          {unsaved && (
            <li id={`${id}-row-null`} role="option" aria-selected>
              <span
                className={
                  open.draft.title.trim() ? styles.title : styles.untitled
                }
              >
                {open.draft.title.trim() || "New command"}
              </span>
            </li>
          )}
          {wanted && visible.length === 0 && !unsaved && (
            <li role="presentation" className={styles.noMatch}>
              No commands found
            </li>
          )}
        </ul>
        {deleted && (
          <div className={styles.deleted} role="status">
            <span>Deleted “{commandName(deleted.entry) || "Untitled"}”</span>
            <button type="button" onClick={undoDelete}>
              Undo
            </button>
          </div>
        )}
        <div className={styles.actions} role="toolbar" aria-label="Commands">
          <button
            type="button"
            onClick={() => start(BLANK, "title")}
            title="New command"
            aria-label="New command"
          >
            <IconAdd />
          </button>
          <button
            type="button"
            onClick={duplicate}
            disabled={open?.index == null}
            title="Duplicate"
            aria-label="Duplicate"
          >
            <IconDuplicate />
          </button>
          <button
            type="button"
            onClick={remove}
            disabled={!open}
            title="Delete"
            aria-label="Delete"
          >
            <IconDelete />
          </button>
          <span className={styles.spacer} />
          <button
            type="button"
            onClick={() => move(-1)}
            disabled={!canMove}
            title={`Move up (${ALT}↑)`}
            aria-label="Move up"
          >
            <IconMove />
          </button>
          <button
            type="button"
            onClick={() => move(1)}
            disabled={!canMove}
            title={`Move down (${ALT}↓)`}
            aria-label="Move down"
          >
            <IconMove down />
          </button>
        </div>
      </div>
      <div
        id={`${id}-editor`}
        className={styles.editor}
        onBlur={(e) => {
          // A window losing the focus leaves it on the field.
          if (e.target !== document.activeElement) save();
        }}
      >
        {open ? (
          <>
            <CommandForm
              key={open.id}
              value={open.draft}
              index={open.index}
              onChange={(draft, whole) => {
                setOpen({ ...latest.current!, draft: complete(draft) });
                if (whole) save();
              }}
              preferences={preferences}
              paneHandle={paneHandle}
              preview={preview}
              target={previews?.target}
              offeredHere={isOffered(open.draft, state)}
              autoFocus={open.focus}
            />
            {store.error && (
              <div className={`${styles.error} selectable`} role="alert">
                Couldn’t save: {store.error}
              </div>
            )}
            <TemplateReference />
            <div className={styles.editorActions}>
              {revertible && (
                <button
                  type="button"
                  onClick={() => {
                    setOpen({ ...open, draft: open.original! });
                    save();
                    listbox.current?.focus();
                  }}
                  title="Discard changes to this command"
                >
                  Revert
                </button>
              )}
              <button
                type="button"
                className={styles.runNow}
                disabled={!run.trim() || !preview || !!preview.problem}
                onClick={() => {
                  save();
                  safe(ipc.runCommandEntry(paneHandle, open.draft));
                }}
              >
                Run Now
              </button>
            </div>
          </>
        ) : (
          <div className={styles.empty}>
            <p>No user commands yet. Start with an example:</p>
            <div className={styles.starters}>
              {STARTERS.map((starter) => (
                <button
                  key={starter.title}
                  type="button"
                  onClick={() => start(starter, "run")}
                >
                  {starter.title}
                  <code>{starter.run}</code>
                </button>
              ))}
            </div>
            <button type="button" onClick={() => start(BLANK, "title")}>
              New Command
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

const ALT = navigator.platform.startsWith("Mac") ? "⌥" : "Alt+";
