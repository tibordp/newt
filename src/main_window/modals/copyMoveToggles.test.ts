import { describe, expect, it } from "vitest";

import { advancedToggleRemembered, changedToggles } from "./copyMoveToggles";

const linux = { preserve_xattrs: false, preserve_streams: false };
const mac = { preserve_xattrs: true, preserve_streams: true };

describe("changedToggles", () => {
  it("remembers a toggle changed from its default", () => {
    const options = { ...linux, preserve_xattrs: true };
    expect(changedToggles(options, linux, linux)).toEqual([
      ["preserve_xattrs", true],
    ]);
  });

  it("forgets one changed back to its default", () => {
    const opened = { ...linux, preserve_xattrs: true };
    expect(changedToggles(linux, opened, linux)).toEqual([
      ["preserve_xattrs", null],
    ]);
  });

  it("leaves alone one that a filesystem happens to agree with", () => {
    // Remembered on Linux files, and the default on a Mac's.
    expect(changedToggles(mac, mac, mac)).toEqual([]);
  });
});

describe("advancedToggleRemembered", () => {
  it("ignores the toggles outside the fold", () => {
    const stock = { ...mac, preserve_timestamps: true };
    expect(
      advancedToggleRemembered({ ...stock, preserve_timestamps: false }, stock),
    ).toBe(false);
    expect(
      advancedToggleRemembered({ ...stock, preserve_streams: false }, stock),
    ).toBe(true);
  });
});
