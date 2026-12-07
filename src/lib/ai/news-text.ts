// How Settings words Market news. Rust keeps the state; this file only words it.
import { day } from "../app/format";

/** One source Nura checks, as Settings › Market news shows it (spec §8.2). */
export type FeedView = {
  feed: string;
  label: string;
  checked: number | null;
  succeeded: number | null;
  /** Three failed checks in a row. */
  stale: boolean;
  /** For a stale feed, the last time it worked, or its first failure when it never did. Unix seconds. */
  since: number | null;
};

export type NewsStatus = { on: boolean; hosts: [string, string]; states: string[]; feeds: FeedView[] };

/** What the consent dialog says Nura asks each host for. */
export const ASKS = [
  "The CMS newsroom feed",
  "Federal Register documents from CMS that mention Medicare Advantage",
  "CMS's monthly Medicare Advantage enrollment and penetration files",
  "CMS's plan crosswalk and Star Ratings data tables",
];

/** "CMS newsroom: couldn't check since {date}", for a stale feed. Nothing for one that works. */
export function staleText(feed: FeedView): string | null {
  if (!feed.stale) return null;
  const since = feed.since === null ? null : new Date(feed.since * 1000).toISOString().slice(0, 10);
  return since ? `${feed.label}: couldn't check since ${day(since)}` : `${feed.label}: couldn't check yet`;
}
