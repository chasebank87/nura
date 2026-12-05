// How hard a passphrase is to guess, for the iCloud recovery record (ticket 19). The same rule as
// `strength` in src-tauri/src/sync/recovery.rs, which refuses "weak" when the record is turned on.

export type Strength = { bits: number; label: "weak" | "fair" | "good" | "strong" };

/** A deliberately cautious guess: the characters used, at half their face value since people pick
 * patterns, or about 11 bits per word for a phrase of separate words, whichever is more. */
export function strength(passphrase: string): Strength {
  const chars = [...passphrase];
  const has = (test: (c: string) => boolean) => chars.some(test);
  const pool =
    (has((c) => c >= "a" && c <= "z") ? 26 : 0) +
    (has((c) => c >= "A" && c <= "Z") ? 26 : 0) +
    (has((c) => c >= "0" && c <= "9") ? 10 : 0) +
    (has((c) => !/^[A-Za-z0-9]$/.test(c)) ? 33 : 0);
  const fromChars = chars.length * Math.log2(Math.max(pool, 1)) * 0.5;
  const fromWords = passphrase.split(/\s+/).filter((w) => [...w].length >= 3).length * 11;
  const bits = Math.floor(Math.max(fromChars, fromWords));
  const label = bits < 45 ? "weak" : bits < 60 ? "fair" : bits < 75 ? "good" : "strong";
  return { bits, label };
}

/** The words the page shows under the meter. */
export const strengthWords: Record<Strength["label"], string> = {
  weak: "Weak. Too easy to guess for a recovery record.",
  fair: "Fair. Someone with a lot of computing power could guess it in time.",
  good: "Good. Hard to guess, though a longer passphrase is safer.",
  strong: "Strong. Very hard to guess.",
};
