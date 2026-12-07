// Web research (spec §8.3): the words of the confirmation dialog and of the Settings switch. Rust checks the scope
// again on Search and builds the request; this file only words it. No Svelte, so the tests can check every line.

/** The topics `web_research` takes, in the order the picker shows them, with the words Rust sends for each. */
export const TOPICS: readonly (readonly [string, string])[] = [
  ["carrier_entry_exit", "carrier entries and exits"],
  ["star_ratings_changes", "Star Ratings changes"],
  ["ma_penetration", "Medicare Advantage enrollment and penetration"],
  ["cms_rule_changes", "CMS rule changes"],
  ["snp_changes", "Special Needs Plan changes"],
  ["part_d_changes", "Part D changes"],
  ["broker_compensation", "agent and broker compensation"],
  ["state_insurance_bulletins", "state insurance department bulletins"],
];

/** The carriers a search may name (spec §8.3). */
export const CARRIERS: readonly (readonly [string, string])[] = [
  ["unitedhealthcare", "UnitedHealthcare"],
  ["humana", "Humana"],
  ["aetna", "Aetna"],
  ["elevance_health", "Elevance Health"],
  ["centene", "Centene"],
  ["molina_healthcare", "Molina Healthcare"],
  ["devoted_health", "Devoted Health"],
  ["alignment_health", "Alignment Health"],
  ["scan_health_plan", "SCAN Health Plan"],
  ["hcsc", "Health Care Service Corporation"],
  ["cigna", "Cigna"],
];

/** A scope as the tool takes it, and as Search sends it back. Empty fields are left out. */
export type Scope = { topic: string; state?: string; county_fips?: string; carrier?: string; year?: number };

/** The picker values: strings, with "" for "any". */
export type Picked = { topic: string; state: string; county: string; carrier: string; year: string };

const text = (value: unknown) => (typeof value === "string" ? value : "");

/** The model's proposal as picker values. Anything the pickers don't offer starts empty. */
export function picked(args: Record<string, unknown>): Picked {
  const topic = text(args.topic);
  const carrier = text(args.carrier);
  return {
    topic: TOPICS.some(([id]) => id === topic) ? topic : TOPICS[0][0],
    state: text(args.state),
    county: text(args.county_fips),
    carrier: CARRIERS.some(([id]) => id === carrier) ? carrier : "",
    year: typeof args.year === "number" ? String(args.year) : "",
  };
}

/** What Search sends: the topic, and each field the user kept. */
export function scopeOf(p: Picked): Scope {
  const scope: Scope = { topic: p.topic };
  if (p.state) scope.state = p.state;
  if (p.county) scope.county_fips = p.county;
  if (p.carrier) scope.carrier = p.carrier;
  if (p.year) scope.year = Number(p.year);
  return scope;
}

/** The years the picker offers: last year to the year after next. */
export function years(today: Date = new Date()): string[] {
  const now = today.getFullYear();
  return [now - 1, now, now + 1, now + 2].map(String);
}

const nameOf = (list: readonly (readonly [string, string])[], id: string) => list.find(([key]) => key === id)?.[1] ?? "";

/**
 * "Search the web for carrier entries and exits in Ohio, for Humana?" The words are the ones Exa will see.
 * `place` is the county and state as the page names them, such as "Franklin County, Ohio".
 */
export function question(p: Picked, place: string): string {
  let words = `Search the web for ${nameOf(TOPICS, p.topic)}`;
  if (place) words += ` in ${place}`;
  if (p.carrier) words += `, for ${nameOf(CARRIERS, p.carrier)}`;
  if (p.year) words += `, in ${p.year}`;
  return `${words}?`;
}

/**
 * Whether the question names every place Search would send. Until the state and county names load, a scope with
 * a state or county can't be searched, so Exa never sees a word the user didn't read.
 */
export function named(p: Picked, stateName: string, countyName: string): boolean {
  return (!p.state || stateName !== "") && (!p.county || countyName !== "");
}

export const EXA_SEES = "Exa, the search engine, will see these words.";
export const ONLY_SOURCES = "Results come only from government and carrier websites. Nothing from your book or this conversation is sent.";

/** Settings › Web research. */
export type ResearchStatus = { on: boolean; domains: string[] };
