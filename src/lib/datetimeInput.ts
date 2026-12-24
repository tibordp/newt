import { formatDateTime } from "./datetime";

/// Reads and writes an editable time.
export type DateTimeInput = {
  format: (ms: number) => string;
  /// Unix milliseconds, or `null` for text that isn't a time.
  parse: (text: string) => number | null;
};

type FieldName =
  "year" | "month" | "day" | "hour" | "hour12" | "minute" | "second" | "period";
/// A piece of a rendered time: a field, by number or by one of `names`, or
/// the text between two.
type Token = { literal: string } | { field: FieldName; names?: string[] };

const STRFTIME_FIELDS: Record<string, FieldName> = {
  Y: "year",
  m: "month",
  d: "day",
  e: "day",
  H: "hour",
  I: "hour12",
  M: "minute",
  S: "second",
};

function monthNames(month: "short" | "long", locale?: string): string[] {
  return Array.from({ length: 12 }, (_, i) =>
    new Date(2026, i, 1).toLocaleDateString(locale, { month }),
  );
}

function strftimeTokens(fmt: string, locale?: string): Token[] | null {
  const tokens: Token[] = [];
  for (const [, specifier, literal] of fmt.matchAll(/%(.)|([^%]+|%$)/g)) {
    if (literal !== undefined) tokens.push({ literal });
    else if (specifier === "%") tokens.push({ literal: "%" });
    else if (specifier === "p")
      tokens.push({ field: "period", names: ["AM", "PM"] });
    else if (specifier === "b" || specifier === "B")
      tokens.push({
        field: "month",
        names: monthNames(specifier === "b" ? "short" : "long", locale),
      });
    else if (specifier in STRFTIME_FIELDS)
      tokens.push({ field: STRFTIME_FIELDS[specifier] });
    else return null;
  }
  return tokens;
}

const DATE_PARTS = {
  year: "numeric",
  month: "numeric",
  day: "numeric",
} as const;
const TIME_PARTS = {
  hour: "numeric",
  minute: "numeric",
  second: "numeric",
} as const;

function localeTokens(
  options: Intl.DateTimeFormatOptions,
  locale?: string,
): Token[] | null {
  const format = new Intl.DateTimeFormat(locale, options);
  const parts = format.formatToParts(new Date(2026, 0, 1, 1));
  const period = (hour: number) =>
    format
      .formatToParts(new Date(2026, 0, 1, hour))
      .find((part) => part.type === "dayPeriod")?.value ?? "";
  const twelveHour = parts.some((part) => part.type === "dayPeriod");
  const tokens: Token[] = [];
  for (const { type, value } of parts) {
    switch (type) {
      case "literal":
        tokens.push({ literal: value });
        break;
      case "dayPeriod":
        tokens.push({ field: "period", names: [period(1), period(13)] });
        break;
      case "hour":
        tokens.push({ field: twelveHour ? "hour12" : "hour" });
        break;
      case "year":
      case "month":
      case "day":
      case "minute":
      case "second":
        tokens.push({ field: type });
        break;
      default:
        return null;
    }
  }
  return tokens;
}

/// What `formatDateTime` renders for the same arguments, as tokens.
function displayTokens(
  dateFmt?: string,
  timeFmt?: string,
  locale?: string,
): Token[] | null {
  if (!dateFmt && !timeFmt)
    return localeTokens({ ...DATE_PARTS, ...TIME_PARTS }, locale);
  const date = dateFmt
    ? strftimeTokens(dateFmt, locale)
    : localeTokens(DATE_PARTS, locale);
  const time = timeFmt
    ? strftimeTokens(timeFmt, locale)
    : localeTokens(TIME_PARTS, locale);
  return date && time && [...date, { literal: " " }, ...time];
}

const escapeRegExp = (text: string) =>
  text.replace(/[\\^$.*+?()[\]{}|/-]/g, "\\$&");

/// `null` for a day or an hour that doesn't exist.
function localTime(
  year: number,
  month: number,
  day: number,
  hour: number,
  minute: number,
  second: number,
): number | null {
  const d = new Date(2000, 0, 1);
  d.setFullYear(year, month - 1, day);
  d.setHours(hour, minute, second, 0);
  return d.getFullYear() === year &&
    d.getMonth() === month - 1 &&
    d.getDate() === day &&
    d.getHours() === hour &&
    d.getMinutes() === minute &&
    d.getSeconds() === second
    ? d.getTime()
    : null;
}

function parser(tokens: Token[]): (text: string) => number | null {
  const fields: { field: FieldName; names?: string[] }[] = [];
  const pattern = tokens.map((token) => {
    if ("literal" in token) {
      return token.literal.split(/\s+/).map(escapeRegExp).join("\\s*");
    }
    fields.push(token);
    if (token.names) {
      // The longest first: one name can begin another.
      const names = [...token.names].sort((a, b) => b.length - a.length);
      return `(${names.map(escapeRegExp).join("|")})`;
    }
    return token.field === "year" ? "(\\d{4})" : "\\s*(\\d{1,2})";
  });
  const regex = new RegExp(`^\\s*${pattern.join("")}\\s*$`, "i");

  return (text) => {
    const match = regex.exec(text);
    if (!match) return null;
    const value: Partial<Record<FieldName, number>> = {};
    fields.forEach(({ field, names }, i) => {
      const found = match[i + 1];
      value[field] = names
        ? names.findIndex((n) => n.toLowerCase() === found.toLowerCase()) +
          (field === "month" ? 1 : 0)
        : Number(found);
    });
    const { year, month, day, hour12, minute, second = 0, period } = value;
    let { hour } = value;
    if (hour === undefined && hour12 !== undefined && period !== undefined) {
      if (hour12 < 1 || hour12 > 12) return null;
      hour = (hour12 % 12) + (period ? 12 : 0);
    }
    if (
      year === undefined ||
      month === undefined ||
      day === undefined ||
      hour === undefined ||
      minute === undefined
    )
      return null;
    return localTime(year, month, day, hour, minute, second);
  };
}

function parseIso(text: string): number | null {
  const match =
    /^\s*(\d{4})-(\d{1,2})-(\d{1,2})(?:[\sT]+(\d{1,2}):(\d{2})(?::(\d{2}))?)?\s*$/i.exec(
      text,
    );
  if (!match) return null;
  const [year, month, day, hour, minute, second] = match
    .slice(1)
    .map((n) => Number(n ?? 0));
  return localTime(year, month, day, hour, minute, second);
}

const ISO: DateTimeInput = {
  format: (ms) => formatDateTime(ms, "%Y-%m-%d", "%H:%M:%S"),
  parse: parseIso,
};

const PROBES = [
  new Date(2026, 10, 23, 21, 45, 56),
  new Date(2024, 1, 3, 0, 7, 8),
  new Date(1987, 11, 31, 12, 30, 0),
].map((d) => d.getTime());

/// Times as `formatDateTime` shows them, which can also be typed as
/// `2026-01-31 15:04:05`. A format that doesn't say the whole time (no year,
/// a 12-hour clock without AM and PM) or can't be read back (another
/// calendar's years, other digits) gives way to that form for display too.
export function dateTimeInput(
  dateFmt?: string,
  timeFmt?: string,
  locale?: string,
): DateTimeInput {
  const tokens = displayTokens(dateFmt, timeFmt, locale);
  if (!tokens) return ISO;
  const format = (ms: number) => formatDateTime(ms, dateFmt, timeFmt, locale);
  const parse = parser(tokens);
  const readsBack = PROBES.every((ms) => {
    const read = parse(format(ms));
    // To the minute: a format may leave the seconds out.
    return read === ms || read === ms - (ms % 60_000);
  });
  if (!readsBack) return ISO;
  return { format, parse: (text) => parse(text) ?? parseIso(text) };
}
