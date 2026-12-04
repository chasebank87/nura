import type { Row } from "$lib/app/call";
import { parseMoney } from "$lib/app/format";
import type { Form } from "$lib/app/form.svelte";

/** Turns typed amounts into cents. Marks the field and returns false when one isn't an amount. */
export function toCents(form: Form, patch: Row, fields: string[]): boolean {
  for (const field of fields) {
    if (typeof patch[field] !== "string") continue;
    const cents = parseMoney(patch[field]);
    if (cents !== null && Number.isNaN(cents)) {
      form.errors = { [field]: "Enter an amount of zero or more, like 24.50. Leave it empty if you don't know it." };
      form.problem = "Check the marked field. Everything you typed is still here.";
      requestAnimationFrame(() => document.querySelector<HTMLElement>("[aria-invalid=true]")?.focus());
      return false;
    }
    patch[field] = cents;
  }
  return true;
}
