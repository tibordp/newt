import { describe, expect, it } from "vitest";

import { modeToApply } from "./permissions";

const bits = (mode: number) => ({ set: mode, clear: ~mode & 0o7777 });
const none = { set: 0, clear: 0 };

describe("modeToApply", () => {
  it("sends only the changed bits", () => {
    const options = { recursive: false, otherEdits: false };
    expect(modeToApply(bits(0o755), bits(0o775), options)).toEqual({
      set: 0o020,
      clear: 0,
    });
    expect(modeToApply(bits(0o755), bits(0o750), options)).toEqual({
      set: 0,
      clear: 0o005,
    });
  });

  it("leaves the mode out of a change to something else", () => {
    for (const recursive of [false, true]) {
      expect(
        modeToApply(bits(0o755), bits(0o755), {
          recursive,
          otherEdits: true,
        }),
      ).toEqual(none);
    }
  });

  it("gives a tree the permissions shown", () => {
    // Execute left unchanged, so files and folders each keep theirs.
    const shown = { set: 0o644, clear: 0o7022 };
    for (const otherEdits of [false, true]) {
      expect(
        modeToApply(bits(0o755), shown, { recursive: true, otherEdits }),
      ).toEqual(shown);
    }
    expect(
      modeToApply(bits(0o755), bits(0o755), {
        recursive: true,
        otherEdits: false,
      }),
    ).toEqual(bits(0o755));
  });
});
