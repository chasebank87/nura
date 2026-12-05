// Pure rules of the opt-in download of public CMS plan files. Rust makes every request.
import type { CmsFilesPreview } from "./api";

const plural = (n: number, one: string, many = `${one}s`) => `${n.toLocaleString()} ${n === 1 ? one : many}`;

export type Head = { name: string; size: number | null; last_modified: string | null };
export type Losses = { plans: number; counties: number; figures: number; pbp: boolean };
export type Review = { year: number; release: string; files: Head[]; losses: Losses; preview: CmsFilesPreview; dismissed: boolean };
export type DownloadStatus = {
  on: boolean;
  /** Seconds since 1970. */
  checked_at: number | null;
  succeeded_at: number | null;
  failure: string | null;
  /** Releases waiting for the user, one per year. Empty while the download is off. */
  reviews: Review[];
  /** iPhone and iPad: the two-digit state codes kept, from customers and `more`. Null on the Mac, which keeps every state. */
  states: string[] | null;
  /** States the user added on this device. */
  more: string[];
};
export type Progress = { year: number; step: "checking" | "landscape" | "pbp" | "reading" | "saving" };

const steps: Record<Progress["step"], string> = {
  checking: "Checking cms.gov", landscape: "Downloading the Landscape file", pbp: "Downloading the PBP benefits file",
  reading: "Reading the files", saving: "Saving the plans",
};
/** What a running check is doing, in a few words. */
export const progressText = (p: Progress) => `${steps[p.step] ?? "Working"} for ${p.year}`;
export type Imported = { year: number; release: string | null; plans: number };
export type Outcome = { ran: boolean; busy: boolean; imported: Imported[]; unchanged: number[]; unpublished: number[]; status: DownloadStatus };

/** The host and pages named when the user turns the download on. */
export const HOST = "www.cms.gov";
export const PAGES = [
  "The Prescription Drug Coverage page, which links the Landscape file",
  "The PBP Benefits page for each year",
];
export const FILES = ["The Landscape zip for each year", "The PBP benefits zip for each year"];

const failures: Record<string, string> = {
  offline: "Nura couldn't reach www.cms.gov. Check your internet connection.",
  timeout: "www.cms.gov took longer than 2 minutes to answer.",
  redirect: "www.cms.gov sent Nura to another address, so Nura stopped.",
  too_large: "A file was larger than 100 MB, so Nura didn't download it.",
  refused: "Nura refused an address it wasn't allowed to request.",
  status: "www.cms.gov answered with an error.",
  moved: "The CMS page that links the plan files has moved or changed. You can open www.cms.gov/medicare/coverage/prescription-drug-coverage in a browser, download the files yourself and import them below.",
  unreadable: "The downloaded files couldn't be read.",
  no_states: "No customer has a county or ZIP code yet, so there is no state to download plans for. Add one below, or add customers first.",
};
export const failureText = (code: string) => failures[code] ?? "The check didn't finish.";

/** What a new release leaves out, in one sentence. */
export function lossText(l: Losses): string {
  const parts = [
    l.plans > 0 ? plural(l.plans, "plan") : "",
    l.counties > 0 ? plural(l.counties, "county in a plan's area", "counties in plans' areas") : "",
    l.figures > 0 ? plural(l.figures, "known figure") : "",
    l.pbp ? "all PBP benefit figures" : "",
  ].filter(Boolean);
  if (parts.length === 0) return "It leaves nothing out.";
  const list = parts.length === 1 ? parts[0] : `${parts.slice(0, -1).join(", ")} and ${parts.at(-1)}`;
  return `It leaves out ${list} that your current data has.`;
}

/** What the check did, or an empty string when there is nothing to say. */
export function outcomeText(o: Outcome): string {
  if (o.busy) return "A check is already running.";
  if (!o.ran) return "";
  if (o.status.failure) return failureText(o.status.failure);
  const said = o.imported.map((i) => `Now using the ${i.year} plan data from cms.gov${i.release ? `, release ${i.release}` : ""}.`);
  for (const r of o.status.reviews) said.push(`A new ${r.year} release needs your review.`);
  if (said.length === 0) said.push("Your plan data is up to date.");
  return said.join(" ");
}

/** What the weekly check at launch says, only when something changed. */
export function launchText(o: Outcome): string {
  if (!o.ran || o.status.failure) return "";
  const said = o.imported.map((i) => `Now using the ${i.year} plan data from cms.gov${i.release ? `, release ${i.release}` : ""}.`);
  for (const r of o.status.reviews) said.push(`A new ${r.year} release from cms.gov needs your review in Settings, Plan data.`);
  return said.join(" ");
}

/** A stored time as a local date and time. */
export const when = (seconds: number | null) =>
  seconds === null ? "never" : new Date(seconds * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
