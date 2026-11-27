import { expect, test } from "bun:test";
import { relativeTime } from "../../src/time";

test("relative time switches units at complete minutes, hours and days", () => {
  const at = "2026-01-01T00:00:00Z";
  const start = Date.parse(at);
  expect(relativeTime(at, start + 59_999)).toBe("now");
  expect(relativeTime(at, start + 60_000)).toBe("1 min. ago");
  expect(relativeTime(at, start + 3_599_999)).toBe("59 min. ago");
  expect(relativeTime(at, start + 3_600_000)).toBe("1 hr. ago");
  expect(relativeTime(at, start + 86_400_000)).toBe("yesterday");
  expect(relativeTime(at, start - 86_400_000)).toBe("tomorrow");
});
