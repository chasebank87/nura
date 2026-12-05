// The setup list on Today. Every tick comes from the app's own state, never from a click.

import { device, ios } from "$lib/app/device";
import type { BackupStatus } from "$lib/settings/api";

export type Reminders = { state: "unavailable" | "ask" | "denied" | "allowed"; prefs: { tasks: boolean; events: boolean; daily: boolean } };

/** What Today knows. `undefined` means that status couldn't be read, so its step is left out. */
export type Facts = {
  backup?: Pick<BackupStatus, "schedule" | "folder" | "folder_available" | "last_verified">;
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
  // iPhone and iPad leave backups to the Mac.
  if (f.backup && !ios) {
    const { schedule, folder, folder_available, last_verified } = f.backup;
    const done = folder !== null && folder_available && schedule !== "off" && last_verified !== null;
    const detail = done ? `Nura backs up your vault ${schedule === "daily" ? "every day" : "every week"}, and a backup opened correctly when tested.`
      : folder !== null && !folder_available ? "Nura can't reach your backup folder. Connect it or choose another folder."
      : folder !== null && last_verified !== null ? "Scheduled backups are off. Choose daily or weekly backups."
      : "Choose a backup folder and make a backup. Nura tests that it opens.";
    list.push({
      key: "backup", title: "Set up backups", done, detail,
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
      detail: done ? `Reminders are on for ${remindersOn(prefs)}.` : `Let your ${device} remind you about tasks and events, even while Nura is closed.`,
      actions: [{ label: "Turn on reminders", href: "/settings/reminders" }],
    });
  }
  if (f.planYears) {
    const done = f.planYears.includes(f.year);
    // iPhone and iPad download plan data for their customers' states (owner decision 8).
    list.push({
      key: "plans", title: ios ? `Get ${f.year} plan data` : `Import ${f.year} plan data`, done,
      detail: done ? `CMS plan data for ${f.year} is ready for Compare plans.` : `Compare plans needs CMS plan data for ${f.year} to show what's sold in each county.`,
      actions: [{ label: ios ? "Get plan data" : "Import plan data", href: "/settings/plan-data" }],
    });
  }
  return list;
}

function remindersOn(prefs: Reminders["prefs"]): string {
  const on = [prefs.tasks && "timed tasks", prefs.events && "events", prefs.daily && "the daily reminder"].filter((x): x is string => !!x);
  return on.length < 3 ? on.join(" and ") : `${on.slice(0, -1).join(", ")}, and ${on.at(-1)}`;
}

export const progress = (list: Step[]) => ({ done: list.filter((s) => s.done).length, n: list.length });

/** Every step that could be checked is done. An empty list is not finished: nothing was known. */
export const finished = (list: Step[]) => list.length > 0 && list.every((s) => s.done);

/**
 * Hide the list for good only when every status was read and every step is done.
 * A status that failed to load could still be undone, so it keeps the list around.
 * Reminders that this Mac can't show still count as read.
 */
export const settled = (f: Facts) =>
  f.backup !== undefined && f.customers !== undefined && f.reminders !== undefined && f.planYears !== undefined && finished(steps(f));

/** Show the card once everything is read, while it hasn't been hidden and something is left to do. */
export const showSetup = (loaded: boolean, dismissed: boolean, list: Step[]) => loaded && !dismissed && list.some((s) => !s.done);
