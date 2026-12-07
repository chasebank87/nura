// The enrollment periods. `records/reports/enrollment.rs` holds the same windows and decides which policies count.
export type Season = "aep" | "oep";

const days: Record<Season, [string, string]> = { aep: ["10-15", "12-07"], oep: ["01-01", "03-31"] };

export const isSeason = (name: string): name is Season => name === "aep" || name === "oep";
export const seasonName = (season: Season) => season.toUpperCase();

/** The first and last day of sales in `year`. */
export function seasonDays(season: Season, year: number): { from: string; to: string } {
  return { from: `${year}-${days[season][0]}`, to: `${year}-${days[season][1]}` };
}

/** The latest year whose window has opened by `today`. */
export function latest(season: Season, today: string): number {
  const year = Number(today.slice(0, 4));
  return seasonDays(season, year).from <= today ? year : year - 1;
}

/** The year `from` starts, when it is the first day of a window that has opened. Otherwise the latest. */
export function chosenYear(season: Season, from: string | null, today: string): number {
  const year = Number(from?.slice(0, 4));
  return from && Number.isInteger(year) && seasonDays(season, year).from === from && from <= today ? year : latest(season, today);
}

export function isOpen(season: Season, year: number, today: string): boolean {
  const { from, to } = seasonDays(season, year);
  return from <= today && today <= to;
}

/** The address of one year's report. */
export const seasonHref = (season: Season, year: number) => `/reports?${new URLSearchParams({ report: season, ...seasonDays(season, year) })}`;
