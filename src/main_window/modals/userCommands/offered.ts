import { MainWindowState } from "../../types";

/// Whether the palettes offer a command with this `applies_to` on what the
/// active pane has selected and under its cursor.
export function isOffered(
  command: { applies_to?: string | null },
  state: MainWindowState | null,
): boolean {
  if (!command.applies_to || command.applies_to === "any") return true;
  if (!state || !state.panes) return true;

  const pane = state.panes[state.display_options.active_pane];
  if (!pane) return true;

  const focused = pane.focused
    ? pane.file_window.items.find((f) => (f.key ?? f.name) === pane.focused)
    : undefined;

  switch (command.applies_to) {
    case "file":
      return !!focused && !focused.is_dir;
    case "directory":
      return !!focused && focused.is_dir;
    case "selection":
      return (
        pane.stats.selected_file_count + pane.stats.selected_dir_count > 0 ||
        (!!focused && focused.name !== "..")
      );
    default:
      return true;
  }
}
