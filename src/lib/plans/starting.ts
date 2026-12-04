type Amount = "default_commission" | "default_residual";
type Source = { review: string } & Record<Amount, number | null>;

/** True when an amount is marked as not checked. */
export const unchecked = (plan: Source, field: Amount) => (JSON.parse(plan.review) as string[]).includes(`${field}_unverified`);

/** What a new policy starts with. An amount that nobody checked counts as missing. */
export function startingAmount(plan: Source, field: Amount): number | null {
  const cents = plan[field];
  return cents === null || cents < 0 || unchecked(plan, field) ? null : cents;
}
