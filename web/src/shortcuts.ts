import { strings } from "./strings";

type Scope = "list" | "panel" | "search" | "help";

interface Controls {
  list: { move(step: 1 | -1): void; openIssue(): void; focus(): void };
  search: { focus(): void; clear(): void };
  help: { show(): void; close(): void };
  openChildren(): void;
  parentList(): void;
  closePanel(): void;
}

interface Binding {
  keys: string[];
  when: Scope[];
  run(view: Controls): void;
}

const browsing: Scope[] = ["list", "panel"];
const bindings = {
  nextIssue: {
    keys: ["KeyJ", "ArrowDown"],
    when: browsing,
    run({ list }) {
      list.move(1);
    },
  },
  previousIssue: {
    keys: ["KeyK", "ArrowUp"],
    when: browsing,
    run({ list }) {
      list.move(-1);
    },
  },
  openIssue: {
    keys: ["Enter"],
    when: ["list"],
    run({ list }) {
      list.openIssue();
    },
  },
  openChildren: {
    keys: ["ArrowRight", "KeyL"],
    when: browsing,
    run(view) {
      view.openChildren();
    },
  },
  parentList: {
    keys: ["Backspace", "BracketLeft"],
    when: browsing,
    run(view) {
      view.parentList();
    },
  },
  focusSearch: {
    keys: ["Slash"],
    when: browsing,
    run({ search }) {
      search.focus();
    },
  },
  closePanel: {
    keys: ["Escape"],
    when: ["panel"],
    run(view) {
      view.closePanel();
      view.list.focus();
    },
  },
  clearSearch: {
    keys: ["Escape"],
    when: ["list", "search"],
    run({ search, list }) {
      search.clear();
      list.focus();
    },
  },
  showHelp: {
    keys: ["Shift+Slash"],
    when: browsing,
    run({ help }) {
      help.show();
    },
  },
  closeHelp: {
    keys: ["Escape", "Shift+Slash"],
    when: ["help"],
    run({ help }) {
      help.close();
    },
  },
} satisfies Record<string, Binding>;

type CommandId = keyof typeof bindings;

export const commands: (Binding & { id: CommandId })[] = (
  Object.keys(bindings) as CommandId[]
).map((id) => ({
  id,
  ...bindings[id],
}));

const keyNames = new Map([
  ["ArrowDown", "↓"],
  ["ArrowUp", "↑"],
  ["ArrowRight", "→"],
  ["Escape", "Esc"],
  ["BracketLeft", "["],
  ["Slash", "/"],
  ["Shift+Slash", "?"],
]);

export function shortcutKeys(id: CommandId) {
  return bindings[id].keys
    .map((code) =>
      code.startsWith("Key")
        ? code.slice(3).toLowerCase()
        : (keyNames.get(code) ?? code),
    )
    .join(" / ");
}

export function shortcutTitle(id: CommandId) {
  return strings[id] + " (" + shortcutKeys(id) + ")";
}

type KeyPress = Pick<KeyboardEvent, "key" | "code"> &
  Partial<
    Pick<
      KeyboardEvent,
      | "altKey"
      | "ctrlKey"
      | "metaKey"
      | "shiftKey"
      | "isComposing"
      | "defaultPrevented"
    >
  >;

function shortcutKey(event: KeyPress) {
  if (
    event.defaultPrevented ||
    event.isComposing ||
    event.altKey ||
    event.ctrlKey ||
    event.metaKey
  )
    return undefined;
  // A printed bound character wins wherever it lives (Russian Shift+7, Dvorak J on KeyC).
  // Other characters fall back to the US key in that place, so Russian "о" is j.
  if (event.key === "?") return "Shift+Slash";
  if (event.key === "/") return "Slash";
  if (event.shiftKey) return "Shift+" + event.code;
  if (event.key === "[") return "BracketLeft";
  if (/^[a-z]$/.test(event.key)) return "Key" + event.key.toUpperCase();
  // Named keys are layout-independent, including Enter on the numeric keypad.
  return event.key.length > 1 ? event.key : event.code;
}

export function createShortcutRegistry() {
  // Set iteration follows activation order. Removing a covered scope preserves the others.
  const scopes = new Set<Scope>(["list"]);
  function setActive(scope: Scope, active: boolean) {
    if (active) scopes.add(scope);
    else scopes.delete(scope);
  }
  function commandFor(event: KeyPress) {
    // showModal() makes the page inert, including panels restored by browser Back.
    const scope = scopes.has("help") ? "help" : [...scopes].at(-1);
    const key = shortcutKey(event);
    if (!scope || !key) return undefined;
    const matches = commands.filter(({ keys }) => keys.includes(key));
    // A panel can open above a focused search (numeric input or browser Back).
    // Only keys the search itself binds can interrupt editing there.
    if (
      scope === "panel" &&
      scopes.has("search") &&
      !matches.some(({ when }) => when.includes("search"))
    )
      return undefined;
    return matches.find(({ when }) => when.includes(scope));
  }
  return { setActive, commandFor };
}
