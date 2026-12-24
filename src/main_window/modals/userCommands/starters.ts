import { UserCommandEntry } from "../../../lib/preferences";

const platform = navigator.platform;
const files = (attribute: string) =>
  `{{ files | map(attribute='${attribute}') }}`;

const CHECKSUM = platform.startsWith("Mac")
  ? `shasum -a 256 ${files("name")}`
  : platform.startsWith("Win")
    ? "certutil -hashfile {{ file.name }} SHA256"
    : `sha256sum ${files("name")}`;

/// Commands to begin with, each showing something else a command can do.
export const STARTERS: UserCommandEntry[] = [
  {
    title: "Open in VS Code",
    run: `code ${files("path")}`,
    silent: true,
  },
  {
    title: "Checksum",
    run: CHECKSUM,
    terminal: true,
    keep_terminal_open: true,
    applies_to: "file",
  },
  platform.startsWith("Win")
    ? {
        title: "Copy to other pane",
        run: "copy {{ file.path }} {{ other_dir }}",
        applies_to: "file",
      }
    : {
        title: "Copy to other pane",
        run: `rsync -a --progress ${files("path")} {{ other_dir }}/`,
        terminal: true,
        applies_to: "selection",
      },
  {
    title: "Resize images",
    run: `magick mogrify -resize {{ prompt('Width', '1600') }} ${files("name")}`,
    applies_to: "file",
  },
];
