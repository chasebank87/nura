import { here, ios } from "$lib/app/device";

/** Every settings page: its name, address and what it is for. */
export const places = [
  ["Security", "/settings/security", ios ? "Unlock, passphrase and lock" : "Touch ID, passphrase and idle lock"],
  ["Sync", "/settings/sync", "iCloud sync between your devices"],
  ["Backup", "/settings/backup", ios ? "Restore from a backup file" : "Make, schedule and restore backups"],
  ["Appearance", "/settings/appearance", "Look, Nura and motion"],
  ["Plan types", "/settings/plan-types", "The kinds of plans you sell"],
  ["Activity types", "/settings/activity-types", "The kinds of activities you log"],
  ["Reminders", "/settings/reminders", `When ${here} reminds you`],
  ["Plan data", "/settings/plan-data", "CMS plan files you import"],
  ["Nura assistant", "/settings/nura", "Ask questions about your book and the Medicare market"],
  ["Trash", "/settings/trash", "Restore or remove deleted records"],
  ["Storage", "/settings/storage", `What takes space on ${here}`],
] as const;

/** Sync shows only in a build that can reach iCloud, so a build without it looks as it did before. */
export const cloud = $state({ available: false });
let asked = false;

/** The places this build has. */
export function shown() {
  if (!asked && typeof window !== "undefined") {
    asked = true;
    void import("./api").then(({ sync }) => sync.status()).then((s) => (cloud.available = s.transport.available), () => (asked = false));
  }
  return places.filter(([, to]) => to !== "/settings/sync" || cloud.available);
}
