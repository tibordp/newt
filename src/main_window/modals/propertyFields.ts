import type {
  PropertyRow,
  PropertyTag,
  TagColor,
  UserGroup,
} from "../../lib/bindings";

/// An owner or group as typed: a number, or an account name where `byName`.
export function parseUserGroup(
  text: string,
  byName: boolean,
): UserGroup | null {
  if (/^\d+$/.test(text)) {
    const id = Number(text);
    return id <= 0xffffffff ? { id } : null;
  }
  return byName ? { name: text } : null;
}

/// What a text field asks for: `invalid` for what can't be read, `value`
/// null for no change. `edit` is null until the field is typed in, and one
/// left empty changes nothing. The value shown, typed again, changes only
/// what is below it: a folder's owner, say, given to everything inside.
export function readField<T>(
  edit: string | null,
  shown: string,
  recursive: boolean,
  parse: (text: string) => T | null,
): { value: T | null; invalid: boolean } {
  const text = edit?.trim() ?? "";
  if (text === "" || (text === shown && !recursive)) {
    return { value: null, invalid: false };
  }
  const value = parse(text);
  return { value, invalid: value === null };
}

/// What a click makes of a flag showing `current`. One the files differ on
/// goes through "leave each as it is" (null) as well.
export function nextFlag(
  original: boolean | null,
  current: boolean | null,
): boolean | null {
  if (original !== null) return !current;
  return current === null ? true : current ? false : null;
}

/// What a flag asks for, null for no change; as `readField` has it, the
/// value shown, chosen again, changes only what is below it.
export function readFlag(
  edit: boolean | null | undefined,
  original: boolean | null,
  recursive: boolean,
): boolean | null {
  return edit == null || (edit === original && !recursive) ? null : edit;
}

export type ListEditState = {
  edited: Record<string, string>;
  deleted: string[];
  added: { id: number; key: string; value: string }[];
};

/// What to set and delete to get from `rows` to the edited ones; null if
/// they are the same.
export function listPatch(rows: PropertyRow[], edit: ListEditState) {
  const set: Record<string, string> = {};
  for (const row of rows) {
    const value = edit.edited[row.key];
    if (value !== undefined && value !== row.value?.text) set[row.key] = value;
  }
  // A removed row isn't set, unless it was added again by name.
  for (const key of edit.deleted) delete set[key];
  for (const row of edit.added) {
    const key = row.key.trim();
    if (key !== "") set[key] = row.value;
  }
  const deleted = edit.deleted.filter((key) => !(key in set));
  return Object.keys(set).length > 0 || deleted.length > 0
    ? { set, delete: deleted }
    : null;
}

/// The tag being typed is an added row too, so Apply takes it as it is.
const DRAFT = -1;

/// Finder's own tags are named after their colors.
const TAG_COLORS: Record<string, TagColor> = {
  Gray: "gray",
  Green: "green",
  Purple: "purple",
  Blue: "blue",
  Yellow: "yellow",
  Red: "red",
  Orange: "orange",
};

/// The tags as edited, and the one being typed.
export function tagChips(
  tags: PropertyTag[],
  edit: ListEditState,
): { chips: PropertyTag[]; draft: string } {
  const added = edit.added.filter((r) => r.id !== DRAFT).map((r) => r.key);
  const chips = tags
    .filter((t) => !edit.deleted.includes(t.name) || added.includes(t.name))
    .map((t) => (added.includes(t.name) ? { ...t, on_all: true } : t));
  for (const name of added) {
    if (tags.some((t) => t.name === name)) continue;
    chips.push({ name, color: TAG_COLORS[name] ?? null, on_all: true });
  }
  const draft = edit.added.find((r) => r.id === DRAFT)?.key ?? "";
  return { chips, draft };
}

export function setDraft(edit: ListEditState, text: string): ListEditState {
  const added = edit.added.filter((r) => r.id !== DRAFT);
  if (text) added.push({ id: DRAFT, key: text, value: "" });
  return { ...edit, added };
}

/// Make a tag of what is typed.
export function commitDraft(edit: ListEditState, id: number): ListEditState {
  const name = edit.added.find((r) => r.id === DRAFT)?.key.trim();
  const { added, ...rest } = setDraft(edit, "");
  if (!name || added.some((r) => r.key === name)) return { ...rest, added };
  return { ...rest, added: [...added, { id, key: name, value: "" }] };
}

export function removeTag(
  tags: PropertyTag[],
  edit: ListEditState,
  name: string,
): ListEditState {
  const deleted = edit.deleted.filter((n) => n !== name);
  if (tags.some((t) => t.name === name)) deleted.push(name);
  return {
    ...edit,
    added: edit.added.filter((r) => r.id === DRAFT || r.key !== name),
    deleted,
  };
}
