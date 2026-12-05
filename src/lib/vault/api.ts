import { invoke } from "@tauri-apps/api/core";
import { ios } from "$lib/app/device";

export type Status = {
  state: "new" | "locked" | "open";
  touch_available: boolean;
  touch_enabled: boolean;
  touch_stale: boolean;
  /** What this device calls its biometric unlock: "Touch ID", "Face ID" or "Optic ID". */
  biometry: string;
  wait_seconds: number;
};

/** The biometric unlock's name, from the latest status. Until one loads, the likely name for the device. */
export const bio = { name: ios ? "Face ID" : "Touch ID" };

/** What changes when the biometric unlock must be set up again, for "...which is expected if ...". */
export function enrolledChanged(name = bio.name): string {
  return name === "Touch ID" ? "your fingerprints changed" : `your ${name} changed`;
}

export type AppError = { code: string; reason?: string; wait_seconds?: number };

export const vault = {
  status: () =>
    invoke<Status>("vault_status").then((status) => {
      bio.name = status.biometry;
      return status;
    }),
  create: (passphrase: string) => invoke<void>("vault_create", { passphrase }),
  unlock: (passphrase: string) =>
    invoke<void>("vault_unlock_passphrase", { passphrase }),
  unlockTouch: () => invoke<void>("vault_unlock_touch"),
  enableTouch: (passphrase: string) =>
    invoke<void>("vault_enable_touch", { passphrase }),
  disableTouch: () => invoke<void>("vault_disable_touch"),
  changePassphrase: (current: string, next: string) =>
    invoke<void>("vault_change_passphrase", { current, new: next }),
  resetPassphrase: (next: string) =>
    invoke<void>("vault_reset_passphrase", { new: next }),
  lock: () => invoke<void>("vault_lock"),
  ping: () => invoke<void>("vault_ping"),
};

export function asError(error: unknown): AppError {
  return typeof error === "object" && error !== null && "code" in error
    ? (error as AppError)
    : { code: "unknown" };
}

export function explain(error: AppError): string {
  switch (error.code) {
    case "weak_passphrase":
      return error.reason === "too_short"
        ? "Use 14 characters or more."
        : "That one is too easy to guess. Try a few unrelated words.";
    case "wrong_passphrase":
      return "That passphrase didn't match.";
    case "wait":
      return "Too many tries. Wait a moment.";
    case "touch_unavailable":
      return `${bio.name} isn't available right now. Use your passphrase.`;
    case "touch_cancelled":
      return `${bio.name} was cancelled.`;
    case "touch_invalidated":
      return `${bio.name} must be set up again, which is expected if ${enrolledChanged()}. Use your passphrase.`;
    case "touch_failed":
      return `${bio.name} didn't work. Try again or use your passphrase.`;
    case "low_memory":
      return "This device needs more free memory to check the passphrase. Close other apps, then try again.";
    case "damaged":
      return "Part of your vault is damaged. Nothing was changed.";
    case "newer_version":
      return "A newer version of Nura made this vault. Update the app to open it.";
    case "locked":
      return "The vault is locked.";
    default:
      return "Something went wrong and nothing was changed.";
  }
}
