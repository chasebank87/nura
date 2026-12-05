// The typing rules for CodeBoxes.svelte, one box per digit. Kept apart from the component so bun can test them.
// The code is a string of digits with no gaps: a box past the first empty one can't take focus.

/** The digits in what a box received, without anything else. */
export const digits = (text: string) => text.replace(/\D/g, "");

/** Where focus may go: a box with a digit in it, or the first empty box. */
export const reach = (code: string, at: number, length: number) => Math.max(0, Math.min(at, code.length, length - 1));

/**
 * What a box at `at` received, when the box already showed `old`. The browser puts a typed digit next to the old one,
 * so a box can hold "35" for a moment. Then the new digit is the one that isn't `old`. Longer text is a paste or an autofill.
 */
export function received(old: string, raw: string): string {
  const typed = digits(raw);
  // A letter typed next to the old digit adds nothing, so focus stays put.
  if (old && typed === old && raw !== old) return "";
  if (old && typed.length === 2) return typed.startsWith(old) ? typed.slice(1) : typed.slice(0, 1);
  return typed;
}

/**
 * Puts `typed` into the code from box `at`, writing over what was there. A whole code fills every box, whichever box it lands in.
 * Returns the new code and the box to focus next.
 */
export function enter(code: string, at: number, typed: string, length: number): { code: string; focus: number } {
  if (!typed) return { code, focus: reach(code, at, length) };
  const start = typed.length >= length ? 0 : reach(code, at, length);
  const next = (code.slice(0, start) + typed + code.slice(start + typed.length)).slice(0, length);
  return { code: next, focus: Math.min(start + typed.length, length - 1) };
}

/** Backspace in box `at`. A full box empties and keeps focus. An empty box sends focus back and empties the box before it. */
export function erase(code: string, at: number): { code: string; focus: number } {
  if (at < code.length) return { code: code.slice(0, at) + code.slice(at + 1), focus: at };
  if (at === 0) return { code, focus: 0 };
  return { code: code.slice(0, at - 1) + code.slice(at), focus: at - 1 };
}
