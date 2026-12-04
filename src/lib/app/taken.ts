/** Why part of a restored record couldn't come back. The codes name what has its place. */
const words: Record<string, string> = {
  customer_interest: "The customer already has that plan interest, so the deleted one stays in Trash.",
  document_link: "The document is already linked to that record, so the deleted link stays in Trash.",
  policy_residual: "The policy already has a residual for that month, so the deleted one stays in Trash.",
  task: "The same task is already open, so the deleted one stays in Trash.",
  event_policy: "The policy is already linked to that event, or another event is its main event now. Those links were kept as they are.",
  customer: "The customer is already on that event's list, so the restored entry isn't linked to a customer.",
};
export const taken = (kind: string | undefined) => words[kind ?? ""] ?? "Another record already has this one's place, so it stays in Trash.";
