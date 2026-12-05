import { call, type Receipt, type Row } from "$lib/app/call";

export type Status = "lead" | "prospect" | "client" | "inactive";
export type Listed = {
  id: string; name: string; first_name: string | null; last_name: string | null; member_id: string | null; email: string | null; phone: string | null; zip: string | null; county_fips: string | null;
  birth_date: string | null; status: Status; status_pinned: number; do_not_contact: number; permission: string; permission_refused: number;
  permission_channels: string; review: string; join_date: string | null; version: number; next_follow_up: string | null; in_force: number; interests: string;
};
export type Record_ = Row & { id: string; name: string; first_name: string | null; last_name: string | null; status: Status; version: number };
export type Customer = {
  record: Record_; interests: string[]; history: Row[]; proofs: Row[];
  protected: Protected[]; next_follow_up: string | null;
};
export type Field = "ssn" | "medicare_id";
export type Protected = { field: Field; last4: string };
export type Likely = { id: string; name: string; why: string[] };
export type Person = { id: string; name: string; why: string };
export type Review = { included: Person[]; excluded: Person[] };
export type Opened = { opened: boolean; verdict: "allowed" | "warn" | "blocked"; why: string };
export type PlanType = { id: string; name: string; active: number };
export type State = { fips: string; abbr: string; name: string; counties: [string, string][] };
export type Related = { policies: Row[]; tasks: Row[]; documents: Row[]; events: Row[] };
export type Entry = { kind: string; date: string | null; time: string | null; title: string; detail: string | null; href: string | null };
export type MergePreview = {
  keep: Record_; other: Record_; fields: string[]; permission: boolean;
  protected: { field: Field; keep: string | null; other: string }[]; keep_links: Preview; other_links: Preview;
};
export type CsvPreview = {
  headers: string[]; sample: string[]; mapping: Record<string, number>; total: number; ready: number;
  duplicates: { row: number; name: string; matches: Likely[] }[]; skipped: { row: number; field: string; reason: string }[];
};
export type Preview = { policies: number; tasks: number; activities: number; attendance: number; documents_removed: number; documents_kept: number };

export const customers = {
  list: () => call<Listed[]>("customer_list"),
  get: (id: string) => call<Customer>("customer_get", { id }),
  save: (id: string | null, patch: Row, expected: number | null, interests: string[] | null = null, consent: Row | null = null) =>
    call<Receipt>("customer_save", { id, patch, expected, interests, consent }),
  pin: (id: string, pinned: boolean) => call<Receipt>("customer_pin", { id, pinned }),
  preview: (id: string) => call<Preview>("customer_delete_preview", { id }),
  remove: (id: string) => call<Receipt>("customer_delete", { id }),
  planTypes: () => call<PlanType[]>("customer_plan_types"),
  duplicates: (id: string | null, draft: Row) => call<Likely[]>("customer_duplicates", { id, draft }),
  related: (id: string) => call<Related>("customer_related", { id }),
  timeline: (id: string) => call<Entry[]>("customer_timeline", { id }),
  mergePreview: (keep: string, other: string) => call<MergePreview>("merge_preview", { keep, other }),
  merge: (keep: Record_, other: Record_, choices: Record<string, string>, passphrase: string | null) =>
    call<Receipt>("customer_merge", { keep: keep.id, other: other.id, choices, keepVersion: keep.version, otherVersion: other.version, passphrase }),
  csvPreview: (text: string, mapping: Record<string, number> | null) => call<CsvPreview>("customer_csv_preview", { text, mapping }),
  csvImport: (text: string, mapping: Record<string, number>, also: number[]) => call<Receipt>("customer_csv_import", { text, mapping, also }),
};

export const contact = {
  open: (id: string, kind: "call" | "email" | "map", confirmed: boolean) => call<Opened>("contact_open", { id, kind, confirmed }),
  save: (id: string, patch: Row, expected: number | null) => call<Receipt>("consent_save", { id, patch, expected }),
  history: (id: string) => call<Row[]>("consent_history", { id }),
  review: (ids: string[], channel: "call" | "text" | "email" | "mail", service: boolean) => call<Review>("consent_review", { ids, channel, service }),
  mailing: (ids: string[]) => call<Review>("mailing_review", { ids }),
  exportMailing: (ids: string[]) => call<Review | null>("mailing_export", { ids }),
  saveProof: (customer: string, id: string | null, patch: Row) => call<Receipt>("proof_save", { customer, id, patch }),
  removeProof: (id: string) => call<Receipt>("proof_delete", { id }),
};

export const secrets = {
  reveal: (customer: string, field: Field, passphrase: string | null) => call<string>("protected_reveal", { customer, field, passphrase }),
  copy: (value: string) => call<void>("protected_copy", { value }),
  save: (customer: string, field: Field, value: string | null) => call<Receipt>("protected_save", { customer, field, value }),
  matches: (customer: string, field: Field, value: string) => call<{ id: string; name: string }[]>("protected_matches", { customer, field, value }),
};

// Bundled with the app, so one read is enough while the window lives.
let loading: Promise<State[]> | undefined;
export const counties = () => (loading ??= call<State[]>("county_list").catch((error) => { loading = undefined; throw error; }));
export function countyName(states: State[] | undefined, fips: unknown): string | null {
  const state = states?.find((s) => s.fips === String(fips ?? "").slice(0, 2));
  const county = state?.counties.find(([code]) => code === fips);
  return state && county ? `${county[1]}, ${state.abbr}` : null;
}

/** The counties a ZIP can be in. */
export const zipCounties = (zip: string) => call<string[]>("zip_counties", { zip });

/** A county in words, also when none is set or its code isn't in the list. */
export const countyText = (states: State[] | undefined, fips: string | null) => countyName(states, fips) ?? (fips ? `Code ${fips}` : "Unknown");

/** A state in words from its 2-digit code, the first part of a county code. */
export const stateText = (states: State[] | undefined, code: string) => states?.find((s) => s.fips === code)?.name ?? `Code ${code}`;

/** The whole name from its parts, as the app saves it. */
export const fullName = (first: string | null | undefined, last: string | null | undefined) =>
  [first, last].map((p) => p?.trim() ?? "").filter(Boolean).join(" ");

export const secretName = (field: string) => (field === "ssn" ? "Social Security number" : "Medicare ID");
export const fieldNames: Record<string, string> = {
  name: "Name", first_name: "First name", last_name: "Last name", email: "Email", phone: "Phone", address: "Address", zip: "ZIP", county_fips: "County", birth_date: "Birth date", member_id: "Member ID",
  current_coverage: "Current coverage", join_date: "Join date", status: "Status", notes: "Notes", permission: "Permission to Contact (PTC)",
  ssn: "Social Security number", medicare_id: "Medicare ID",
};
/** Why a customer may or may not be contacted, in words. */
export const whyName: Record<string, string> = {
  granted: "PTC granted", do_not_contact: "Do not contact", denied: "PTC denied", refusal_unverified: "Refusal not reviewed",
  channel_not_allowed: "Not allowed on this channel", unknown: "PTC unknown", unverified: "PTC unverified", no_address: "No address",
};
export const matchName: Record<string, string> = {
  email: "the same email", phone: "the same phone", name_and_birth: "the same name and birth date", member_id: "the same member ID", ssn: "the same Social Security number", medicare_id: "the same Medicare ID",
};
export const matchText = (l: Likely) => l.why.map((w) => matchName[w] ?? w).join(" and ");
export const list = (json: unknown): string[] => { try { const v = JSON.parse(String(json)); return Array.isArray(v) ? v : []; } catch { return []; } };

export const statuses = [["lead", "Lead"], ["prospect", "Prospect"], ["client", "Client"], ["inactive", "Inactive"]] as const;
export const statusName = (s: string) => statuses.find(([k]) => k === s)?.[1] ?? s;
export const statusTone = (s: string) => (({ lead: "accent", prospect: "info", client: "good" }) as const)[s as "lead"] ?? "plain";

/** Consent in words. Do Not Contact always wins. */
export function consent(c: { do_not_contact: unknown; permission: unknown; permission_refused: unknown; permission_channels: unknown }): { text: string; tone: "good" | "warn" | "bad" } {
  if (c.do_not_contact) return { text: "Do not contact", tone: "bad" };
  if (c.permission_refused) return { text: "Refusal not reviewed", tone: "bad" };
  if (c.permission === "denied") return { text: "Contact denied", tone: "bad" };
  if (c.permission === "granted") {
    const allowed = list(c.permission_channels);
    if (allowed.length === 0) return { text: "No channel allowed", tone: "bad" };
    return { text: `${allowed.join(", ").replace(/^./, (l) => l.toUpperCase())} allowed`, tone: "good" };
  }
  return { text: c.permission === "unverified" ? "PTC unverified" : "PTC unknown", tone: "warn" };
}
