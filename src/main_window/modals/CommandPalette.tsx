import { Fragment, useMemo, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { Command } from "cmdk";
import { safe, safeCommand } from "../../lib/ipc";
import { PreferencesState } from "../../lib/preferences";
import { MainWindowState } from "../types";
import { Palette, Highlight, fuzzyMatch } from "./Palette";
import styles from "./CommandPalette.module.scss";
import { commands } from "../../lib/bindings";
import { renderShortcut } from "./settings/keybindingHelpers";
import { isOffered } from "./userCommands/offered";

const IS_MAC = navigator.platform.startsWith("Mac");
const preventAutoFocus = (e: Event) => e.preventDefault();

export default function CommandPalette({
  preferences,
  state,
  categoryFilter,
}: {
  preferences: PreferencesState | null;
  state: MainWindowState | null;
  categoryFilter?: string | null;
}) {
  const [filter, setFilter] = useState("");
  const [selected, setSelected] = useState("");
  // The palette of user commands also makes them.
  const making = categoryFilter === "User";
  const line = making ? filter.trim() : "";

  const paneHandle =
    state?.display_options.panes_focused && state?.display_options.active_pane;

  const allCommands = preferences?.commands ?? [];

  const filteredCommands = useMemo(() => {
    let ret = allCommands.map((command) => ({
      ...fuzzyMatch(filter, command.name),
      command,
    }));

    ret = ret.filter(
      ({ matches, command }) =>
        matches &&
        // Viewer/editor commands dispatch in their own windows, not here
        command.scope === "main" &&
        // Hide internal commands from palette
        command.id !== "command_palette" &&
        command.id !== "hot_paths" &&
        command.id !== "user_commands" &&
        (!command.needs_pane || !!paneHandle || paneHandle === 0) &&
        // Category filter (e.g. F9 → "User" only)
        (!categoryFilter || command.category === categoryFilter) &&
        // When condition filtering for user commands
        isOffered(command, state),
    );
    ret.sort((a, b) => b.score - a.score);
    return ret.map(({ command }) => command);
  }, [filter, paneHandle, allCommands, categoryFilter, state]);

  const activePane = state?.display_options.active_pane ?? 0;

  const makeCommand = () =>
    safe(
      commands.openCommandEditor(activePane, null, {
        title: "",
        run: line,
        terminal: true,
      }),
    );

  const editSelected = () => {
    const id = filteredCommands[parseInt(selected, 10)]?.id;
    const index = parseInt(id?.replace("user_command_", "") ?? "", 10);
    const command = preferences?.user_commands[index];
    if (command) safe(commands.openCommandEditor(activePane, index, command));
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (!making) return;
    if (e.key === "F4") {
      editSelected();
    } else if (
      (e.metaKey || e.ctrlKey) &&
      !e.shiftKey &&
      !e.altKey &&
      e.key.toLowerCase() === "n"
    ) {
      makeCommand();
    } else {
      return;
    }
    e.preventDefault();
    e.stopPropagation();
  };

  const onSelect = (value: string) => {
    const index = parseInt(value, 10);
    const command = filteredCommands[index];
    if (!command) return;

    if (command.id.startsWith("user_command_")) {
      const cmdIndex = parseInt(command.id.replace("user_command_", ""), 10);
      safe(commands.runUserCommand(paneHandle || 0, cmdIndex));
    } else {
      safeCommand("cmd_" + command.id, {
        paneHandle: paneHandle || 0,
      });
    }
  };

  return (
    <Dialog.Content
      className={styles.content}
      onCloseAutoFocus={preventAutoFocus}
    >
      <Dialog.Title className="sr-only">Command Palette</Dialog.Title>
      <Palette
        shouldFilter={false}
        label="Filter commands"
        selected={selected}
        onSelectedChange={setSelected}
        onKeyDown={onKeyDown}
      >
        <div className={styles.header}>
          <Command.Input
            value={filter}
            onValueChange={setFilter}
            placeholder={
              making
                ? "Filter commands or enter a command line"
                : "Start typing to filter commands"
            }
          />
        </div>
        <Command.List label="Commands">
          <Command.Empty>No commands found</Command.Empty>
          {filteredCommands.map((command, i) => (
            <Command.Item
              key={`${command.id}-${i}`}
              value={String(i)}
              onSelect={onSelect}
            >
              <span>
                <Highlight
                  text={command.name}
                  filter={filter}
                  highlightClass={styles.highlight}
                />
                {!categoryFilter && command.category === "User" && (
                  <span className={styles.badge}>User</span>
                )}
              </span>
              {command.shortcut_display.length > 0 && (
                <div className={styles.shortcut}>
                  {command.shortcut_display.map((e, i) => (
                    <Fragment key={i}>
                      {i !== 0 ? " + " : ""}
                      <kbd>{e}</kbd>
                    </Fragment>
                  ))}
                </div>
              )}
            </Command.Item>
          ))}
          {line && (
            <Command.Item
              value="run"
              onSelect={() =>
                safe(
                  commands.runCommandEntry(activePane, {
                    title: "",
                    run: line,
                    terminal: true,
                    keep_terminal_open: true,
                  }),
                )
              }
            >
              <span className={styles.line}>
                Run <code>{line}</code>
              </span>
            </Command.Item>
          )}
          {line && (
            <Command.Item value="save" onSelect={makeCommand}>
              <span className={styles.line}>
                Save <code>{line}</code>
              </span>
              <span className={styles.aside}>as command…</span>
            </Command.Item>
          )}
          {making && !line && filteredCommands.length === 0 && (
            <Command.Item value="new" onSelect={makeCommand}>
              New command…
            </Command.Item>
          )}
        </Command.List>
      </Palette>
      {making && (
        <div className={styles.footer}>
          <button
            type="button"
            tabIndex={-1}
            onClick={editSelected}
            disabled={!/^\d+$/.test(selected)}
          >
            Edit <kbd>F4</kbd>
          </button>
          <button type="button" tabIndex={-1} onClick={makeCommand}>
            New{" "}
            <kbd>{renderShortcut(IS_MAC ? "meta+n" : "ctrl+n").join("+")}</kbd>
          </button>
        </div>
      )}
    </Dialog.Content>
  );
}
