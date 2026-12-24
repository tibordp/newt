import type { UserCommandEntry } from "../../../src/lib/bindings";
import { commandPreviews } from "../commandPreviews";
import { behindDialog } from "../demo";
import type { Scene } from "../types";

const userCommands: UserCommandEntry[] = [
  {
    title: "Archive selection",
    run: "tar czf {{ prompt('Archive name', file.stem) }}.tar.gz {{ files | map(attribute='name') }}",
    key: "alt+z",
    applies_to: "selection",
  },
  {
    title: "Build",
    run: "make -C {{ file.path }}",
    terminal: true,
    keep_terminal_open: true,
    applies_to: "directory",
  },
  {
    title: "Git log of file",
    run: "git log --follow -p -- {{ file.name }}",
    terminal: true,
    applies_to: "file",
  },
  {
    title: "Open in VS Code",
    run: "code {{ files | map(attribute='path') }}",
    key: "alt+c",
    silent: true,
  },
];

const scene: Scene = {
  description: "The Settings dialog's Commands tab",
  size: { width: 1100, height: 720 },
  window: "main",
  state: behindDialog(
    {
      type: "settings",
      context: { pane_handle: 0 },
      data: { can_reveal: true, association: null, query: null },
    },
    { focused: "Cargo.toml", selected: ["Cargo.lock", "Cargo.toml"] },
  ),
  preferences: (prefs) => {
    prefs.user_commands = userCommands;
  },
  commands: {
    preview_user_commands: ({ runs }) =>
      commandPreviews(runs as string[], {
        dir: "/Users/demo/src/walker",
        otherDir: "/Users/demo/src/walker/src",
        items: [{ name: "Cargo.lock" }, { name: "Cargo.toml" }],
      }),
  },
  steps: [{ click: 'role=tab[name="Commands"]' }],
};

export default scene;
