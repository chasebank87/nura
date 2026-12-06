import { asError, call, explain, type Receipt } from "$lib/app/call";
import type { Likely } from "$lib/customers/api";

export type Spot = { page: string; x: number; y: number; w: number; h: number };
export type Page = {
  id: string; name: string; state: "waiting" | "read" | "unread"; width: number | null; height: number | null; turn: number;
  seen: boolean; twin: boolean; unclear: boolean; manual: boolean; hidden: [number, number, number, number][];
  /** Found on a spreadsheet print: where each column starts at the top and at the bottom, in page widths. */
  columns: { edges: [number, number][]; named: boolean; sure: boolean } | null;
};
/** A word of a layout that is given a meaning once. */
export type WordView = { text: string; count: number; meaning: string; plan_type: string; confirmed: boolean; cut: boolean; spot: Spot | null };
export type Extra = { carrier: string; statuses: Record<string, string>; products: Record<string, { name: string; plan_type: string }> };
export type Group = {
  signature: string; kind: "sheet" | "table" | "form" | "manual"; headings: string[]; secret: boolean[]; mapping: (string | null)[];
  remembered: boolean; confirmed: boolean; records: number; samples: string[][]; extra: Extra; statuses: WordView[]; products: WordView[];
};
export type Lines = Record<"printed" | "records" | "left" | "unclear" | "unread" | "typed" | "dismissed", number>;
export type Totals = Record<"pages" | "read" | "unread" | "waiting" | "found" | "added" | "updated" | "skipped" | "approved" | "open" | "people" | "people_approved" | "policies_added" | "policies_updated" | "policies_none", number> & { lines: Lines };
export type LeftOut = { page: string; text: string; why: "title" | "heading" | "footer" | "total" | "no_record" };
export type Mode = "add" | "fill";
export type Status = { started: boolean; mode: Mode | null; running: boolean; pages: Page[]; groups: Group[]; left_out: LeftOut[]; totals: Totals };
export type Added = { pages: number; problem: string | null };
export type State = "open" | "approved" | "skipped" | "added" | "updated";
export type Summary = { id: string; name: string; state: State; signature: string; page: string; open: number; twins: number; clear: boolean; lines: number; policies: number };
export type Read = {
  field: string; read: string; value: string | null; marks: string[]; settled: boolean; edited: boolean; reordered: boolean; others: string[]; spots: Spot[];
  /** The first and last name the customer would get. Only the name has them. */
  first: string | null; last: string | null;
};
export type Cell = { text: string; spots: Spot[]; hidden: boolean };
export type Detail = {
  id: string; state: State; reads: Read[]; doubts: string[]; seen: boolean; checked: boolean; likely: Likely[];
  action: "add" | "update" | null; target: string | null; fields: string[]; cells: Cell[];
  carrier: string; lines: LineView[]; offers: Near[]; apart: Near[];
};
export type Near = { id: string; name: string };
export type PolicyChoice = { action: "add" | "update" | "none" | null; target: string | null; fields: string[] };
export type Existing = { id: string; customer_id: string; customer: string; plan_name: string; differences: Difference[] };
/** One printed line of a person, with its policy. */
export type LineView = {
  id: string; reads: Read[]; doubts: string[]; seen: boolean; checked: boolean; open: number; choice: PolicyChoice;
  existing: Existing | null; repeat: string | null; wants: boolean; spots: Spot[];
};
export type Unread = { id: string; spot: Spot; decision: "dismissed" | "typed" | null };
export type Difference = { field: string; now: string | null; new: string };
export type Decision = { state: "open" | "approved" | "skipped"; action?: "add" | "update" | null; target?: string | null; fields?: string[] };
export type Outcome = { receipt: Receipt | null; totals: Totals; reopened: number; finished: boolean; complete: boolean };
export type Word = { t: string; x: number; y: number; w: number; h: number; hidden: boolean };
export type Line = { text: string; y: number; words: Word[] };
export type Manual = { dividers: number[]; starts: number[]; heading: number | null };
/** Fill in missing info: what a printed list fills for customers already in Nura. */
export type FillKind = "ready" | "check" | "question" | "changed" | "gone" | "nothing" | "not_in_nura" | "no_name" | "skipped";
export type FillDetail = "birth_date" | "phone" | "street" | "zip" | "medicare_id" | "member_id";
/** One answer about a printed person. `version` is the customer's version that the review showed. */
export type FillStep = { id: string; target: string | null; state: "approved" | "skipped" | "open"; used?: string[]; version?: number | null };
export type Fill = {
  row: string; field: string; value: string | null; printed: string; from: "paper" | "address" | "zip"; marks: string[]; settled: boolean;
  /** The county by name. */
  shown: string | null; spots: Spot[];
};
/** `open`: Nura isn't sure it read the paper right, so it can't be taken from paper yet. */
export type Diff = { row: string; field: string; now: string; paper: string; used: boolean; open: boolean; spots: Spot[] };
export type Candidate = {
  id: string; name: string; fit: "same" | "near" | "middle" | "no"; agree: FillDetail[]; differ: FillDetail[]; hints: ("email" | "member_id")[];
  /** What Nura has for birth date, phone, address and ZIP. */
  values: [string, string][];
  /** The customer's version when the review was made. */
  version: number | null;
};
export type Conflict = { field: string; values: [string, string][]; chosen: string | null };
export type Entry = {
  id: string; kind: FillKind; how: "auto" | "confirmed" | null; paper_name: string; paper: [string, string][]; customer: Near | null;
  /** The customer's version that this entry shows. */
  version: number | null; fills: Fill[]; differences: Diff[]; candidates: Candidate[]; conflicts: Conflict[]; rows: string[]; spots: Spot[];
};
export type Plan = {
  summary: {
    customers: number; values: number; by_field: [string, number][]; questions: number; checks: number; changed: number; nothing: number;
    skipped: { not_in_nura: number; no_name: number; by_you: number; unread_lines: number };
  };
  entries: Entry[];
};
export type Devices = { state: "idle" | "opening" | "scanning"; problem: string | null; scanners: { id: string; name: string }[]; waiting: number; added: number; problems: string[] };

export const scan = {
  status: () => call<Status>("scan_status"),
  start: (confirmed: boolean, mode: Mode = "add") => call<void>("scan_start", { confirmed, mode }),
  add: (token: string) => call<Added>("scan_add", { token }),
  image: (page: string) => call<ArrayBuffer>("scan_page_image", { page }),
  move: (page: string, to: number) => call<void>("scan_page_move", { page, to }),
  turn: (page: string) => call<void>("scan_page_turn", { page }),
  removePage: (page: string) => call<void>("scan_page_remove", { page }),
  read: () => call<void>("scan_read"),
  stop: () => call<void>("scan_stop"),
  progress: () => call<{ running: boolean; done: number; total: number }>("scan_progress"),
  lines: (page: string) => call<[Line[], Manual | null]>("scan_lines", { page }),
  mark: (page: string, manual: Manual | null) => call<void>("scan_mark", { page, manual }),
  match: (signature: string, mapping: (string | null)[], extra: Extra | null = null) => call<void>("scan_match", { signature, mapping, extra }),
  columns: (pages: string[]) => call<void>("scan_columns", { pages }),
  unread: () => call<Unread[]>("scan_unread"),
  decideLine: (id: string, decision: Unread["decision"]) => call<void>("scan_unread_decide", { id, decision }),
  join: (id: string, other: string | null) => call<void>("scan_join", { id, with: other }),
  policy: (id: string, action: PolicyChoice["action"], fields: string[] = []) => call<void>("scan_policy", { id, action, fields }),
  records: () => call<Summary[]>("scan_records"),
  record: (id: string) => call<Detail>("scan_record", { id }),
  differences: (id: string, customer: string) => call<Difference[]>("scan_differences", { id, customer }),
  edit: (id: string, field: string, value: string | null) => call<void>("scan_edit", { id, field, value }),
  settle: (id: string, field: string, right: boolean) => call<void>("scan_settle", { id, field, right }),
  decide: (id: string, decision: Decision) => call<void>("scan_decide", { id, decision }),
  approveClear: (expected: number) => call<void>("scan_approve_clear", { expected }),
  finish: (status: string, keep: boolean, finish: boolean) => call<Outcome>("scan_finish", { status, keep, finish }),
  discard: () => call<void>("scan_discard"),
  devices: () => call<Devices>("scan_devices"),
  closeDevices: () => call<void>("scan_devices_close"),
  scanner: (id: string) => call<void>("scan_scanner_start", { id }),
  camera: () => call<void>("scan_camera"),
  /** Hands the pages to another device as one PDF document. The scan stays here. */
  send: (name: string) => call<Receipt>("scan_send", { name }),
  /** Adds the pages of a document, such as a scan sent from an iPhone. */
  addDocument: (version: string) => call<Added>("scan_add_document", { version }),
  /** Brings the decisions of a fill scan up to date and says what Nura would fill. */
  fillReview: () => call<Plan>("scan_fill_review"),
  /** Answers for one tap, all or none: the same person (`approved` with a customer), not to fill (`skipped`), or
   * back to what Nura found (`open`). When a customer changed since the review, nothing is decided. Returns the
   * plan after the answers. */
  fillDecide: (steps: FillStep[]) => call<Plan>("scan_fill_decide", { steps: steps.map((s) => ({ used: [], version: null, ...s })) }),
  /** `expected` is the number of customers the button showed. */
  fillApply: (expected: number, keep: boolean, finish: boolean) => call<Outcome>("scan_fill_apply", { expected, keep, finish }),
};

export function explainScan(raw: unknown): string {
  const error = asError(raw);
  if (error.code === "busy") return "Nura is still reading or adding pages. Wait until it is done.";
  if (error.code === "conflict") return "Something changed meanwhile. Look at it again. Nothing was overwritten.";
  if (error.code === "damaged") return "A page picture is missing or damaged. Remove that page and add it again.";
  if (error.code === "not_downloaded") return "That document is still in iCloud. Open it in Documents once so it downloads, then add its pages.";
  if (error.code !== "invalid") return explain(error);
  if (error.field === "mode") return "This scan is for another job. Finish or discard it first.";
  if (error.field === "record") return "Some values still need a look.";
  if (error.field === "action") return "This may be someone you already have. Choose what to do first.";
  if (error.field === "fields") return "Choose at least one value to change.";
  if (error.field === "target") return "Another record already updates this customer, or the customer is gone.";
  if (error.field === "carrier") return "Enter the carrier on the Match step first.";
  if (error.field === "policy_owner") return "That policy belongs to a customer you have. Choose to update them, or leave the policy as it is.";
  if (error.field === "policy") return "Another line already updates this policy, or the policy is gone.";
  if (error.field === "mapping" && error.reason === "required") return "Match the columns first.";
  if (error.field === "mapping") return "Each field can be used once. Use Name, or First name and Last name.";
  if (error.field === "records") return "That is more than 10,000 records. Remove some pages and scan them separately.";
  if (error.field === "starts") return "Mark at least one line that starts a record.";
  return explain(error);
}
