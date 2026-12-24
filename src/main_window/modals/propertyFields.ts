import type { UserGroup } from "../../lib/bindings";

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
