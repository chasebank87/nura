// The setup list on Today. Every tick comes from the app's own state, never from a click.

export type Reminders = { state: "unavailable" | "ask" | "denied" | "allowed"; prefs: { tasks: boolean; events: boolean; daily: boolean } };

/** What Today knows. `undefined` means that status couldn't be read, so its step is left out. */
export type Facts = {
  backup?: { folder: string | null; last_verified: number | null };
  customers?: number;
  reminders?: Reminders;
  /** Plan years with CMS data on this Mac. */
  planYears?: number[];
  /** The year being sold, from salesYear(). */
  year: number;
};

export type Action = { label: string; href: string };
export type Step = { key: "backup" | "customers" | "reminders" | "plans"; title: string; detail: string; done: boolean; actions: Action[] };

export const DISMISSED = "setup:dismissed";

export function steps(f: Facts): Step[] {
  const list: Step[] = [];
  if (f.backup) {
    const done = f.backup.folder !== null && f.backup.last_verified !== null;
    list.push({
      key: "backup", title: "Set up backups", done,
      detail: done ? "Nura backs up your vault, and a backup opened correctly when tested." : "Choose a backup folder and make a backup. Nura tests that it opens.",
      actions: [{ label: "Set up backups", href: "/settings/backup" }],
    });
  }
  if (f.customers !== undefined) {
    const done = f.customers > 0;
    list.push({
      key: "customers", title: "Add your customers", done,
      detail: done ? `${f.customers.toLocaleString()} ${f.customers === 1 ? "customer is" : "customers are"} in Nura.` : "Bring in a spreadsheet, scan paper forms, or add people one at a time.",
      actions: [{ label: "Import a CSV", href: "/customers/import" }, { label: "Scan printouts", href: "/customers/scan" }, { label: "Add a customer", href: "/customers/new" }],
    });
  }
  // A copy of Nura that can't show reminders can't finish this step, so it isn't asked.
  if (f.reminders && f.reminders.state !== "unavailable") {
    const { state, prefs } = f.reminders;
    const done = state === "allowed" && (prefs.tasks || prefs.events || prefs.daily);
    list.push({
      key: "reminders", title: "Turn on reminders", done,
      detail: done ? "Your Mac reminds you about tasks and events." : "Let your Mac remind you about tasks and events, even while Nura is closed.",
      actions: [{ label: "Turn on reminders", href: "/settings/reminders" }],
    });
  }
  if (f.planYears) {
    const done = f.planYears.includes(f.year);
    list.push({
      key: "plans", title: `Import ${f.year} plan data`, done,
      detail: done ? `CMS plan data for ${f.year} is ready for Compare plans.` : `Compare plans needs CMS plan data for ${f.year} to show what's sold in each county.`,
      actions: [{ label: "Import plan data", href: "/settings/plan-data" }],
    });
  }
  return list;
}

export const progress = (list: Step[]) => ({ done: list.filter((s) => s.done).length, n: list.length });

/** Every step that could be checked is done. An empty list is not finished: nothing was known. */
export const finished = (list: Step[]) => list.length > 0 && list.every((s) => s.done);

/** Show the card once everything is read, while it hasn't been hidden and something is left to do. */
export const showSetup = (loaded: boolean, dismissed: boolean, list: Step[]) => loaded && !dismissed && list.some((s) => !s.done);
