export type Command = "palette" | "new" | "save" | "find" | "settings" | "undo" | "close";
type Keys = { key: string; metaKey: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean };

const keys: Record<string, Command> = { k: "palette", n: "new", s: "save", f: "find", ",": "settings", z: "undo" };

/** The command for a key press, if it is one. While text is edited, Command-Z belongs to the text. */
export function shortcut(event: Keys, editing: boolean): Command | null {
  if (!event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return null;
  const command = keys[event.key.toLowerCase()] ?? null;
  return command === "undo" && editing ? null : command;
}

const sections = ["customers", "policies", "plans", "activities", "tasks", "events", "documents"];

/** The page that Command-N opens, or null where there is nothing to make. */
export function newPage(path: string): string | null {
  const section = path.split("/")[1];
  return sections.includes(section) ? `/${section}/new` : null;
}

/** True for an address inside the app that can be opened again. */
export function isPlace(path: unknown): path is string {
  return typeof path === "string" && path.length <= 2000 && /^\/(?![/\\])[^\\\s]*$/.test(path);
}

/** Whether the page keeps its scroll position. A new tab or filter of one page is not a new page. */
export function keepsPlace(type: string, from: string | undefined, to: string | undefined): boolean {
  return type === "popstate" || type === "enter" || from === to;
}

/** The same press can arrive as a key and as a menu command. This lets one through. */
export class Once {
  #at = new Map<string, number>();
  allow(name: string, now = Date.now()): boolean {
    if (now - (this.#at.get(name) ?? -Infinity) < 150) return false;
    this.#at.set(name, now);
    return true;
  }
}
