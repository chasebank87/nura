// The Settings page's values as Rust keeps them, and the rule for the release config's record.
export type Answered = "counsel" | "owner_accepts";
export type Answer = { by: Answered; text: string; on: string };
export type ReleaseRecord = { q1: Answer; q2: Answer; q10: Answer };
export type Release = "restricted" | "full";
export type AiPrefs = {
  enabled: boolean;
  model: string;
  default_model: string;
  checklist: string[];
  narrator: string | null;
  this_device: string;
  insights: boolean;
  commission: boolean;
  release: Release;
  record: ReleaseRecord | null;
  retention: "30" | "90" | "365" | "never";
};
export type ModelChoice = { id: string; name: string; input: number; output: number };

/** Counsel's three questions (spec §16), as the record form asks them. */
export const QUESTIONS = [
  ["q1", "Q1", "Will counsel confirm that county-level counts under Nura's rules are not individually identifiable?"],
  ["q2", "Q2", "Same for the general facts Nura sends about a client you pick, under a random code."],
  ["q10", "Q10", "May Nura send general facts and rows about one record you introduce, such as a client, policy, task or activity?"],
] as const;

export const RELEASE_TEXT: Record<Release, string> = {
  restricted: "Restricted: Nura sends states and 3-digit ZIP areas only, and no general facts about one client.",
  full: "Full: Nura may send counties and general facts about a client you pick, under the rules above.",
};

/** Whether a record answers all three questions, as Rust requires before `full`. */
export function complete(record: Partial<ReleaseRecord>): record is ReleaseRecord {
  return (["q1", "q2", "q10"] as const).every((q) => {
    const a = record[q];
    return !!a && (a.by === "counsel" || a.by === "owner_accepts") && a.text.trim().length > 0 && /^\d{4}-\d{2}-\d{2}$/.test(a.on);
  });
}

/** A model's price, per million tokens. */
export const priceText = (m: ModelChoice) => `$${m.input.toFixed(2)} in, $${m.output.toFixed(2)} out per million tokens`;
