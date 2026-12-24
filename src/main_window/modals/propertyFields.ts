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
