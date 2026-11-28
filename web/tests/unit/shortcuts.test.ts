import { expect, test } from "bun:test";
import { createShortcutRegistry } from "../../src/shortcuts";

test("Escape belongs to the top scope, and closing it restores the previous binding", () => {
  const escape = { key: "Escape", code: "Escape" };
  const registry = createShortcutRegistry();
  registry.setActive("panel", true);
  registry.setActive("search", true);
  expect(registry.commandFor(escape)?.id).toBe("clearSearch");
  registry.setActive("panel", false);
  registry.setActive("panel", true);
  expect(registry.commandFor(escape)?.id).toBe("closePanel");
  expect(registry.commandFor({ key: "j", code: "KeyJ" })).toBeUndefined();
  registry.setActive("search", false);
  expect(registry.commandFor(escape)?.id).toBe("closePanel");
  registry.setActive("panel", false);
  expect(registry.commandFor(escape)?.id).toBe("clearSearch");
});

test("editing, composition and modified browser shortcuts keep their keys", () => {
  const registry = createShortcutRegistry();
  const j = { key: "о", code: "KeyJ" };
  for (const modifier of [
    "metaKey",
    "ctrlKey",
    "altKey",
    "shiftKey",
    "isComposing",
    "defaultPrevented",
  ]) {
    expect(registry.commandFor({ ...j, [modifier]: true })).toBeUndefined();
  }
  registry.setActive("search", true);
  expect(registry.commandFor(j)).toBeUndefined();
  registry.setActive("search", false);
  registry.setActive("help", true);
  expect(registry.commandFor(j)).toBeUndefined();
});

test("English and Russian key events invoke the same list commands", () => {
  const registry = createShortcutRegistry();
  for (const [code, english, russian, id] of [
    ["KeyJ", "j", "о", "nextIssue"],
    ["KeyK", "k", "л", "previousIssue"],
    ["KeyL", "l", "д", "openChildren"],
    ["BracketLeft", "[", "х", "parentList"],
    ["Slash", "/", ".", "focusSearch"],
  ] as const) {
    for (const key of [english, russian]) {
      expect(registry.commandFor({ key, code })?.id).toBe(id);
    }
  }
  // Dvorak prints j on KeyC and h on KeyJ. The printed Latin letter decides.
  expect(registry.commandFor({ key: "j", code: "KeyC" })?.id).toBe("nextIssue");
  expect(registry.commandFor({ key: "h", code: "KeyJ" })).toBeUndefined();
  expect(registry.commandFor({ key: "[", code: "Minus" })?.id).toBe(
    "parentList",
  );
  for (const [code, key] of [
    ["Slash", "?"],
    ["Slash", ","],
    ["Digit7", "?"],
  ] as const) {
    expect(registry.commandFor({ key, code, shiftKey: true })?.id).toBe(
      "showHelp",
    );
  }
});
