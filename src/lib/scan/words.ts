import type { LeftOut, State } from "./api";

/** Fields a column can be. Some are parts that join into one. */
export const choices = [
  ["name", "Name"], ["first_name", "First name"], ["last_name", "Last name"], ["birth_date", "Birth date"], ["member_id", "Member ID"], ["phone", "Phone"], ["email", "Email"],
  ["address", "Address"], ["address2", "Address line 2, added to the address"], ["address3", "Address line 3, added to the address"],
  ["city", "City, added to the address"], ["state", "State, added to the address"], ["zip", "ZIP"], ["county", "County, to go with the ZIP"],
  ["current_coverage", "Current coverage"], ["status", "Customer status"], ["join_date", "Join date"], ["notes", "Notes"],
] as const;

/** For a spreadsheet on a computer screen. */
export const screenTip = "Scanning a spreadsheet on a computer screen? Turn the screen brightness up, avoid glare, and hold the phone square to the screen so the row numbers and column names are in the photo.";

/** What a column can say about a policy. Each line then makes one. */
export const policyChoices = [
  ["product", "Product"], ["policy_number", "Policy number"], ["effective_date", "Effective date"], ["end_date", "Last coverage date"],
  ["sale_date", "Signature date, as the sale date"], ["policy_status", "Policy status"], ["allowance", "Healthy Options Allowance"],
] as const;

export const policyNames: Record<string, string> = {
  product: "Product", policy_number: "Policy number", effective_date: "Effective", end_date: "Last day", sale_date: "Signed", policy_status: "Status", allowance: "Allowance",
};
/** What a status word can mean. */
export const meanings = [
  ["active", "Active"], ["ended", "Ended"], ["pending", "Pending, an application"], ["cancelled", "Cancelled, never started"], ["none", "No policy"],
] as const;
export const meaningName = (key: string | null) => (key === "none" ? "No policy" : key ? key[0].toUpperCase() + key.slice(1) : "");
export const allowanceName = (key: string | null | undefined) => (key === "qualified" ? "Qualified" : key === "not_qualified" ? "Not qualified" : "Unknown");

export const whyLeft: Record<LeftOut["why"], string> = {
  title: "Title or other text outside the records", heading: "Column names", footer: "Page number, date or print note", total: "Total", no_record: "Belongs to no record",
};

export const refused: Record<string, string> = {
  not_a_page: "can't be read. It may be damaged, protected with a password, or not a PDF or picture.",
  unreadable: "couldn't be opened.",
  too_large: "is over 100 MB.",
  too_many: "has too many pages. One scan holds 200.",
  stopped: "was stopped, so none of its pages were added.",
};

export const deviceProblem: Record<string, string> = {
  gone: "The scanner is no longer connected.",
  refused: "The scanner didn't answer, or another app is using it.",
  empty: "The feeder is empty. Put the pages in and scan again.",
  failed: "The scan stopped before the end. Pages that came through are here.",
  no_camera: "This device has no camera Nura can use. You can still add files.",
  stopped: "Nura was locked, so the camera pages weren't kept. Scan them again.",
};

/** What a mark means, in words. */
export function markText(mark: string, field: string): string {
  switch (mark) {
    case "low_confidence": return "The text was hard to read.";
    case "stray_character": return field === "name" ? "It has a character that names don't usually have." : "It has a character that doesn't belong here.";
    case "two_digit_year": return "The year has two digits, so the century isn't known.";
    case "format": return "It doesn't follow the rules for this field.";
    case "phone_length": return "A US phone number has ten digits. This one doesn't.";
    case "future": return "This date is in the future.";
    case "too_long": return "It is too long for this field.";
    case "not_allowed": return "It isn't one of the choices for this field.";
    case "hidden": return "It looks like a Social Security number or Medicare ID, so it wasn't kept.";
    case "crosses_column": return "It lies across two columns, so part of it may belong to the next one.";
    case "between_rows": return "It sits between two rows of the photo, so it may belong to the person above or below.";
    case "name_part": return "Only one part of the name was read.";
    case "required": return "A customer needs a name.";
    case "disagree": return "Two looks at it read it differently.";
    case "cut_off": return "Its end is cut off on paper.";
    case "not_printed": return "Only number signs are printed, so the value isn't on paper.";
    case "text_gateway": return "This address sends text messages to a phone. It stays out of the email unless you keep it.";
    case "unread": return "There is print here that couldn't be read.";
    case "word": return "This word has no meaning yet. Say what it means on the Match step, or choose it here.";
    case "missing": return field === "end_date" ? "An ended policy needs its last day." : field === "product" ? "A policy needs a product." : field === "policy_status" ? "A policy needs a status." : "A policy with this status needs this date.";
    case "order": return "The last day is before the effective date.";
    case "conflict": return field === "end_date" ? "The status says ended, and this day is still to come." : "The status says active, and the last day has passed.";
    case "lines_differ": return "The lines of this person say different things.";
    case "lookalike": return field === "email" ? "The name is spelled differently here, in letters that look alike, such as i and l." : "The email spells this name differently, in letters that look alike, such as i and l.";
    default: return "Check this value.";
  }
}

export const doubtText: Record<string, string> = {
  alone: "There is only one value on this line, so it may not be a person.",
  wrapped_start: "The first value was on two lines. Check that they belong together.",
  start: "The first value of this row wasn't read, so it may belong to the row above.",
  twice: "The same label is here twice, so two people may be in one record.",
  over_page: "The first line of the next page was added to this record.",
  below: "A line below was added to this record. It may be someone else whose name wasn't read.",
  fit: "The columns of this page are not sure, so a value may be in the wrong one.",
  unread: "The reader saw nothing on this line. Type what it says.",
  packed: "The columns are very close on this line, so a value may be in the wrong one.",
};

/** Two-digit years, as the dates they could be. The future is left out. */
export function centuries(read: string, today: string): string[] {
  const found = /^\s*(\d{1,2})[/.-](\d{1,2})[/.-](\d{2})\s*$/.exec(read);
  if (!found) return [];
  const [, month, day, year] = found;
  return ["19", "20"].map((c) => `${c}${year}-${month.padStart(2, "0")}-${day.padStart(2, "0")}`).filter((date) => {
    const [y, m, d] = date.split("-").map(Number);
    const real = new Date(Date.UTC(y, m - 1, d));
    return real.getUTCMonth() === m - 1 && real.getUTCDate() === d && date <= today;
  });
}

/** The next record in a list that still needs an answer, going around once. */
export function nextOpen(list: readonly { id: string; state: State }[], from: string): string | null {
  const at = list.findIndex((r) => r.id === from);
  const order = [...list.slice(at + 1), ...list.slice(0, Math.max(0, at))];
  return order.find((r) => r.state === "open")?.id ?? null;
}
