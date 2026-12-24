import { describe, expect, it } from "vitest";

import { formatDateTime } from "./datetime";
import { dateTimeInput } from "./datetimeInput";

const evening = new Date(2026, 6, 4, 21, 5, 7).getTime();
const midnight = new Date(1999, 11, 31, 0, 0, 0).getTime();
const ISO = "2026-07-04 21:05:07";

describe("dateTimeInput", () => {
  it("reads back what the locale shows", () => {
    for (const locale of [
      "en-US",
      "en-GB",
      "sl-SI",
      "de-DE",
      "ja-JP",
      "ko-KR",
    ]) {
      const input = dateTimeInput("", "", locale);
      expect(input.format(evening), locale).toBe(
        formatDateTime(evening, "", "", locale),
      );
      for (const ms of [evening, midnight]) {
        expect(input.parse(input.format(ms)), locale).toBe(ms);
      }
    }
  });

  it("reads back what a format shows", () => {
    for (const [date, time] of [
      ["%d.%m.%Y", "%H:%M:%S"],
      ["%e %B %Y", "%I:%M:%S %p"],
      ["%b %d, %Y", ""],
      ["", "%H:%M:%S"],
    ]) {
      const input = dateTimeInput(date, time, "en-US");
      expect(input.format(evening)).toBe(
        formatDateTime(evening, date, time, "en-US"),
      );
      for (const ms of [evening, midnight]) {
        expect(input.parse(input.format(ms)), `${date} ${time}`).toBe(ms);
      }
    }
  });

  it("takes a time without its seconds", () => {
    const input = dateTimeInput("%Y-%m-%d", "%H:%M", "en-US");
    expect(input.format(evening)).toBe("2026-07-04 21:05");
    expect(input.parse("2026-07-04 21:05")).toBe(evening - 7_000);
  });

  it("falls back to ISO for a format that doesn't say it all", () => {
    for (const [date, time] of [
      ["%d %b", "%H:%M"],
      ["%d.%m.%y", "%H:%M"],
      ["%Y-%m-%d", "%I:%M"],
      ["%a %Y-%m-%d", "%H:%M"],
    ]) {
      expect(dateTimeInput(date, time, "en-US").format(evening)).toBe(ISO);
    }
    expect(dateTimeInput("", "", "th-TH").format(evening)).toBe(ISO);
  });

  it("takes ISO whatever the format", () => {
    const input = dateTimeInput("", "", "en-US");
    expect(input.parse(ISO)).toBe(evening);
    expect(input.parse("2026-07-04T21:05")).toBe(evening - 7_000);
    expect(input.parse("2026-07-04")).toBe(new Date(2026, 6, 4).getTime());
  });

  it("refuses what isn't a time", () => {
    const input = dateTimeInput("", "", "en-US");
    for (const text of [
      "",
      "yesterday",
      "2026-02-30",
      "2026-07-04 24:00",
      "7/4/2026",
      "7/4/2026, 13:05:07 PM",
    ]) {
      expect(input.parse(text), text).toBeNull();
    }
  });
});
