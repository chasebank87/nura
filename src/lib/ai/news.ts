// The Market news commands. The wording is in news-text.ts.
import { call } from "$lib/app/call";
import type { NewsStatus } from "./news-text";

export * from "./news-text";

export const news = {
  status: () => call<NewsStatus>("market_news_status"),
  turn: (on: boolean) => call<NewsStatus>("market_news_turn", { on }),
  states: (states: string[]) => call<NewsStatus>("market_news_states", { states }),
  /** Checks the due feeds. Rust asks nothing while Market news is off. */
  check: () => call<unknown>("market_news_check"),
};

