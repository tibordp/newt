import { describe, expect, it } from "vitest";

import {
  commitDraft,
  type ListEditState,
  listPatch,
  parseUserGroup,
  nextFlag,
  readField,
  readFlag,
  removeTag,
  setDraft,
  tagChips,
} from "./propertyFields";

const unchanged = { value: null, invalid: false };
const read = (edit: string | null, recursive = false, byName = true) =>
  readField(edit, "deploy", recursive, (text) => parseUserGroup(text, byName));

describe("readField", () => {
  it("changes nothing until typed in, or when left empty", () => {
    for (const recursive of [false, true]) {
      expect(read(null, recursive)).toEqual(unchanged);
      expect(read("  ", recursive)).toEqual(unchanged);
    }
  });

  it("applies the value shown only to what is below", () => {
    expect(read("deploy")).toEqual(unchanged);
    expect(read("deploy", true)).toEqual({
      value: { name: "deploy" },
      invalid: false,
    });
  });

  it("reads names and numbers", () => {
    expect(read(" root ").value).toEqual({ name: "root" });
    expect(read("0").value).toEqual({ id: 0 });
    expect(read("4294967296")).toEqual({ value: null, invalid: true });
  });

  it("refuses names where only numbers can be set", () => {
    expect(read("root", false, false)).toEqual({ value: null, invalid: true });
    expect(read("33", false, false).value).toEqual({ id: 33 });
  });
});

describe("flags", () => {
  it("toggle, and pass through leaving alone only where files differ", () => {
    expect(nextFlag(false, false)).toBe(true);
    expect(nextFlag(false, true)).toBe(false);
    const cycle = [null, true, false, null] as const;
    for (let i = 0; i < 3; i++) {
      expect(nextFlag(null, cycle[i])).toBe(cycle[i + 1]);
    }
  });

  it("ask for a change only when there is one", () => {
    expect(readFlag(undefined, true, true)).toBe(null);
    expect(readFlag(null, null, true)).toBe(null);
    expect(readFlag(true, null, false)).toBe(true);
    expect(readFlag(false, true, false)).toBe(false);
    // The folder's own value, chosen again for what is in it.
    expect(readFlag(false, false, false)).toBe(null);
    expect(readFlag(false, false, true)).toBe(false);
  });
});

describe("listPatch", () => {
  const row = (key: string, value: string | null) => ({
    key,
    label: key,
    value: value === null ? null : { text: value },
    editable: true,
    removable: true,
  });
  const rows = [row("a", "1"), row("b", null)];
  const edit = { edited: {}, deleted: [] as string[], added: [] };

  it("is nothing without a difference", () => {
    expect(listPatch(rows, edit)).toBeNull();
    expect(listPatch(rows, { ...edit, edited: { a: "1" } })).toBeNull();
    const blank = [{ id: 0, key: " ", value: "x" }];
    expect(listPatch(rows, { ...edit, added: blank })).toBeNull();
  });

  it("sets what changed and what was added", () => {
    const added = [{ id: 0, key: " c ", value: "3" }];
    expect(listPatch(rows, { ...edit, edited: { b: "2" }, added })).toEqual({
      set: { b: "2", c: "3" },
      delete: [],
    });
  });

  it("removes a row though it was edited, unless it is added again", () => {
    const removed = { ...edit, edited: { a: "2" }, deleted: ["a"] };
    expect(listPatch(rows, removed)).toEqual({ set: {}, delete: ["a"] });
    const added = [{ id: 0, key: "a", value: "3" }];
    expect(listPatch(rows, { ...removed, added })).toEqual({
      set: { a: "3" },
      delete: [],
    });
  });
});

describe("tags", () => {
  const tags = [
    { name: "Red", color: "red" as const, on_all: true },
    { name: "Work", color: null, on_all: false },
  ];
  const none: ListEditState = { edited: {}, deleted: [], added: [] };
  const add = (edit: ListEditState, name: string) =>
    commitDraft(setDraft(edit, name), edit.added.length);
  const names = (edit: ListEditState) =>
    tagChips(tags, edit).chips.map((t) => t.name);

  it("takes what is typed before it is a tag", () => {
    const edit = setDraft(none, "Home");
    expect(tagChips(tags, edit)).toEqual({ chips: tags, draft: "Home" });
    expect(listPatch([], edit)).toEqual({ set: { Home: "" }, delete: [] });
    expect(listPatch([], setDraft(edit, ""))).toBeNull();
  });

  it("adds a tag once", () => {
    const edit = add(add(none, " Blue "), "Blue");
    expect(names(edit)).toEqual(["Red", "Work", "Blue"]);
    expect(tagChips(tags, edit).chips[2].color).toBe("blue");
  });

  it("gives a tag some have to all", () => {
    const edit = add(none, "Work");
    expect(tagChips(tags, edit).chips[1].on_all).toBe(true);
    expect(listPatch([], edit)).toEqual({ set: { Work: "" }, delete: [] });
  });

  it("removes a tag, and takes it back when typed again", () => {
    const removed = removeTag(tags, none, "Red");
    expect(names(removed)).toEqual(["Work"]);
    expect(listPatch([], removed)).toEqual({ set: {}, delete: ["Red"] });
    expect(names(add(removed, "Red"))).toEqual(["Red", "Work"]);
    expect(
      listPatch([], removeTag(tags, add(none, "Home"), "Home")),
    ).toBeNull();
  });
});
