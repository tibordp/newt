import { describe, expect, it } from "vitest";

import {
  follow,
  matchingValues,
  openTag,
  replacedRange,
  tokenize,
  withoutKey,
} from "./template";

const command = (title: string, key: string | null = null) => ({
  title,
  run: `run ${title}`,
  key,
});

describe("tokenize", () => {
  it("keeps every character", () => {
    for (const run of [
      "",
      "ls",
      "tar czf {{ file.stem }}.tgz {{ files | map(attribute='name') }}",
      "{% if file %}\n{{ dir\n}}{% endif %}{# why #} {{ unfinished | raw",
    ]) {
      expect(
        tokenize(run)
          .map((t) => t.text)
          .join(""),
      ).toBe(run);
    }
  });

  it("tells values, filters and text apart", () => {
    expect(tokenize("a {{ b | raw }} c")).toEqual([
      { text: "a ", kind: "text" },
      { text: "{{ b ", kind: "tag" },
      { text: "| raw", kind: "filter" },
      { text: " }}", kind: "tag" },
      { text: " c", kind: "text" },
    ]);
  });
});

describe("completion", () => {
  it("is for the tag being typed", () => {
    expect(openTag("ls {{ fi", 8)).toEqual({ from: 3, query: "fi" });
    expect(openTag("ls {{", 5)).toEqual({ from: 3, query: "" });
    expect(openTag("ls {{ dir }}", 12)).toBeNull();
    expect(openTag("ls {{ dir }}", 8)).toEqual({ from: 3, query: "di" });
    expect(openTag("ls {", 4)).toBeNull();
  });

  it("offers what matches, but not what is there already", () => {
    expect(matchingValues("stem").map((v) => v.insert)).toEqual(["file.stem"]);
    expect(matchingValues("other_dir")).toEqual([]);
    expect(matchingValues("nothing")).toEqual([]);
  });

  it("replaces the tag, closed or not", () => {
    expect(replacedRange("ls {{ fi", 8)).toEqual([3, 8]);
    expect(replacedRange("ls {{ fi }} -l", 8)).toEqual([3, 11]);
    expect(replacedRange("ls  -l", 3)).toEqual([3, 3]);
  });
});

describe("the list", () => {
  it("gives a shortcut to one command", () => {
    const list = [command("a", "alt+a"), command("b", "alt+a"), command("c")];
    expect(withoutKey(list, "alt+a", 1).map((c) => c.key)).toEqual([
      null,
      "alt+a",
      null,
    ]);
  });

  it("finds a command again after a change from outside", () => {
    const [a, b, c] = ["a", "b", "c"].map((t) => command(t));
    expect(follow([a, b, c], 1, b)).toBe(1);
    expect(follow([b, c], 1, b)).toBe(0);
    expect(follow([a, { ...b, run: "else" }, c], 1, b)).toBe(1);
    expect(follow([a, c], 1, b)).toBeNull();
    expect(follow([], 0, a)).toBeNull();
  });
});
