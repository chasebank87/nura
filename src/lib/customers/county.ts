/**
 * The county to fill in for a typed ZIP, or null to leave the field alone. A county that the user chose stays.
 * `suggested` is the county that an earlier ZIP filled in.
 */
export function suggest(candidates: string[], current: string, suggested: string): string | null {
  const ours = current === "" || current === suggested;
  if (!ours) return null;
  // Several counties need a choice, and none means unknown.
  const next = candidates.length === 1 ? candidates[0] : "";
  return next === current ? null : next;
}
