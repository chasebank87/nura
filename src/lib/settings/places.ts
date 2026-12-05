import { here, ios } from "$lib/app/device";

/** Every settings page: its name, address and what it is for. */
export const places = [
  ["Security", "/settings/security", "Touch ID, passphrase and idle lock"],
  ["Backup", "/settings/backup", ios ? "Restore from a backup file" : "Make, schedule and restore backups"],
  ["Appearance", "/settings/appearance", "Look, Nura and motion"],
  ["Plan types", "/settings/plan-types", "The kinds of plans you sell"],
  ["Activity types", "/settings/activity-types", "The kinds of activities you log"],
  ["Reminders", "/settings/reminders", `When ${here} reminds you`],
  ["Plan data", "/settings/plan-data", "CMS plan files you import"],
  ["Trash", "/settings/trash", "Restore or remove deleted records"],
  ["Storage", "/settings/storage", `What takes space on ${here}`],
] as const;
