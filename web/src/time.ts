const relative = new Intl.RelativeTimeFormat("en", {
  numeric: "auto",
  style: "short",
});
const absolute = new Intl.DateTimeFormat("en", {
  dateStyle: "medium",
  timeStyle: "short",
});
const units: [Intl.RelativeTimeFormatUnit, number][] = [
  ["year", 365 * 24 * 60],
  ["month", 30 * 24 * 60],
  ["day", 24 * 60],
  ["hour", 60],
  ["minute", 1],
];

export function relativeTime(at: string, now: number) {
  const minutes = (Date.parse(at) - now) / 60_000;
  for (const [unit, size] of units) {
    if (Math.abs(minutes) >= size)
      return relative.format(Math.trunc(minutes / size), unit);
  }
  return relative.format(0, "second");
}

export function absoluteTime(at: string) {
  return absolute.format(new Date(at));
}
