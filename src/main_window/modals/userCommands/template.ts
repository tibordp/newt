import { UserCommandEntry } from "../../../lib/preferences";

export type Token = { text: string; kind: "text" | "tag" | "filter" };

/// A command line split up for highlighting: its `{{ … }}` and `{% … %}`,
/// and the filters in them.
export function tokenize(run: string): Token[] {
  const tokens: Token[] = [];
  const push = (text: string, kind: Token["kind"]) => {
    if (text) tokens.push({ text, kind });
  };
  let at = 0;
  for (const tag of run.matchAll(
    /\{\{.*?(?:\}\}|$)|\{%.*?(?:%\}|$)|\{#.*?(?:#\}|$)/gs,
  )) {
    push(run.slice(at, tag.index), "text");
    at = tag.index + tag[0].length;
    let from = 0;
    for (const filter of tag[0].matchAll(/\|\s*\w+/g)) {
      push(tag[0].slice(from, filter.index), "tag");
      push(filter[0], "filter");
      from = filter.index + filter[0].length;
    }
    push(tag[0].slice(from), "tag");
  }
  push(run.slice(at), "text");
  return tokens;
}

export type TemplateValue = {
  /// What goes between the braces.
  insert: string;
  label: string;
  group: string;
  /// Stands in for the value it has now, where it has none.
  about?: string;
};

export const TEMPLATE_VALUES: TemplateValue[] = [
  {
    insert: "files | map(attribute='path')",
    label: "files → path",
    group: "Selected items",
  },
  {
    insert: "files | map(attribute='name')",
    label: "files → name",
    group: "Selected items",
  },
  ...["path", "name", "stem", "ext"].map((attribute) => ({
    insert: `file.${attribute}`,
    label: `file.${attribute}`,
    group: "First selected item",
  })),
  { insert: "dir", label: "dir", group: "Folders" },
  { insert: "other_dir", label: "other_dir", group: "Folders" },
  {
    insert: "prompt('Label', 'default')",
    label: "prompt",
    group: "User input",
    about: "Ask for text before running",
  },
  {
    insert: "confirm('Are you sure?')",
    label: "confirm",
    group: "User input",
    about: "Ask for confirmation before running",
  },
];

/// The `{{` being typed at `caret`: where it starts, and what follows it.
export function openTag(
  run: string,
  caret: number,
): { from: number; query: string } | null {
  const before = run.slice(0, caret);
  const from = before.lastIndexOf("{{");
  if (from < 0 || before.indexOf("}}", from) >= 0) return null;
  return { from, query: before.slice(from + 2).trim() };
}

export function matchingValues(query: string): TemplateValue[] {
  const wanted = query.toLowerCase();
  return TEMPLATE_VALUES.filter(
    (value) =>
      value.insert !== query &&
      (value.insert.toLowerCase().includes(wanted) ||
        value.label.toLowerCase().includes(wanted)),
  );
}

/// The stretch of `run` a value picked at `caret` replaces: the `{{` being
/// typed, and its `}}` if it already has one.
export function replacedRange(run: string, caret: number): [number, number] {
  const tag = openTag(run, caret);
  if (!tag) return [caret, caret];
  const closing = run.slice(caret).match(/^\s*\}\}/);
  return [tag.from, caret + (closing?.[0].length ?? 0)];
}

export const OFFERED_FOR = [
  { value: "", label: "Always" },
  { value: "selection", label: "Any item" },
  { value: "file", label: "Files" },
  { value: "directory", label: "Folders" },
] as const;

/// An entry with everything it can leave out spelled out, so that two can be
/// compared.
export function complete(entry: UserCommandEntry): Required<UserCommandEntry> {
  return {
    title: entry.title,
    run: entry.run,
    key: entry.key || null,
    terminal: !!entry.terminal,
    silent: !!entry.silent,
    keep_terminal_open: !!entry.keep_terminal_open,
    applies_to:
      entry.applies_to && entry.applies_to !== "any" ? entry.applies_to : null,
  };
}

export function sameCommand(a: UserCommandEntry, b: UserCommandEntry) {
  return JSON.stringify(complete(a)) === JSON.stringify(complete(b));
}

/// As the backend names it (`UserCommandEntry::name`).
export function commandName(entry: UserCommandEntry): string {
  return entry.title.trim() || entry.run.trim().split("\n")[0];
}

/// `list` with `key` taken from every command but the one at `keeper`.
export function withoutKey(
  list: UserCommandEntry[],
  key: string,
  keeper: number | null,
): UserCommandEntry[] {
  return list.map((entry, i) =>
    i !== keeper && entry.key === key ? { ...entry, key: null } : entry,
  );
}

/// Where the command that was `saved` at `index` is in a list changed from
/// outside, or null when it's gone.
export function follow(
  list: UserCommandEntry[],
  index: number,
  saved: UserCommandEntry,
): number | null {
  if (list[index] && sameCommand(list[index], saved)) return index;
  const moved = list.findIndex((entry) => sameCommand(entry, saved));
  if (moved >= 0) return moved;
  return list[index]?.title === saved.title ? index : null;
}
