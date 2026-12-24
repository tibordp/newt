import { describe, expect, it } from "vitest";

import { parseUserGroup, readField } from "./propertyFields";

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
