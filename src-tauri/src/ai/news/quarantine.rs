//! The news quarantine (spec §4.10, §8.2). New public items are summarized in a separate call with no tools
//! and no book data: its context holds each item's sanitized title and publisher summary, ten items to a
//! call. The reply must match a strict schema, one entry per item with topics, states, counties, carriers
//! and a summary of at most 300 characters. Rust checks it again; a batch that fails is dropped, and its
//! items keep the publisher's summary. What passes becomes `RefText` when a tool sends it.
//!
//! Each call goes through `Outbound`, the tripwire, an `ai_egress` row and the monthly budget. With the
//! assistant off nothing is sent, and every item shows with the publisher's summary.

use serde_json::Value;

use crate::{
    ai::{
        budget::{self, NEWS_BATCH},
        outbound::{NewsItem, Outbound, Request, SUMMARIZER, ToolSet, quarantine_schema},
        sent::Db,
        structured::{self, Env, Failed},
        tools::schema,
        wire::{Fips, Public, Usps, sanitize},
    },
    error::Result,
    records::market::{self, Cache, Summary},
};

/// How far back an item counts as new, in days. Older items keep the publisher's summary.
pub const DAYS: u64 = 30;

/// Whether the model may summarize an item at all. Only the government feeds; KFF items, when phase 6
/// adds them, never are (spec §8.1).
pub fn summarizable(item: &market::NewsItem) -> bool {
    matches!(item.source.as_str(), "cms_newsroom" | "federal_register")
}

/// The item as the quarantine call sees it: title and publisher summary, sanitized. Nothing else.
pub fn wire(item: &market::NewsItem) -> NewsItem {
    NewsItem {
        title: sanitize(Public::NewsTitle, &item.title),
        summary: sanitize(Public::NewsSummary, &item.summary),
    }
}

/// The summaries a reply gives for a batch of `n` items, in order. `None` when the reply breaks the
/// schema, names a state or county that doesn't exist, or leaves a summary empty: the whole batch is
/// dropped.
pub fn check(reply: &Value, n: usize) -> Option<Vec<Summary>> {
    if !schema::valid(&quarantine_schema(n), reply) {
        return None;
    }
    let strings = |v: &Value| -> Option<Vec<String>> {
        v.as_array()?.iter().map(|s| s.as_str().map(str::to_owned)).collect()
    };
    let mut out = vec![];
    for entry in reply["items"].as_array()? {
        let states = strings(&entry["states"])?;
        let counties = strings(&entry["counties"])?;
        if !states.iter().all(|s| Usps::parse(s).is_some())
            || !counties.iter().all(|c| Fips::parse(c).is_some())
        {
            return None;
        }
        let summary = sanitize(Public::NewsSummary, entry["summary"].as_str()?).as_str().to_owned();
        if summary.is_empty() {
            return None;
        }
        out.push(Summary {
            topics: strings(&entry["topics"])?,
            states,
            counties,
            carriers: strings(&entry["carriers"])?,
            summary,
        });
    }
    (out.len() == n).then_some(out)
}

/// What a run did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ran {
    pub calls: usize,
    pub summarized: usize,
    pub dropped: usize,
}

/// Summarizes the cache's new items in batches of ten, while the assistant is on. A batch whose reply fails
/// the checks, or that the tripwire stops, is dropped and remembered, so it isn't sent again. A call that
/// failed or wasn't sent, as at the budget's cap or offline, stops the run; its items wait for the next one.
pub fn run<D: Db>(env: &Env<D>, cache: &Cache) -> Result<Ran> {
    let mut ran = Ran::default();
    if !env.db.write(|db| crate::ai::enabled(db))? {
        return Ok(ran);
    }
    let since = env.today - chrono::Days::new(DAYS);
    let pending: Vec<(String, NewsItem)> = cache
        .unsummarized(since)?
        .iter()
        .filter(|i| summarizable(i))
        .map(|i| (i.url.clone(), wire(i)))
        .collect();
    if pending.is_empty() {
        return Ok(ran);
    }
    let Ok((routing, prices)) = structured::route(env) else { return Ok(ran) };
    let overhead = budget::tokens(SUMMARIZER.len() + quarantine_schema(NEWS_BATCH).to_string().len() + 1024);
    let size =
        |(_, item): &(String, NewsItem)| budget::tokens(serde_json::to_vec(item).map_or(0, |b| b.len()));
    for batch in budget::batches(&pending, NEWS_BATCH, overhead, size) {
        let routing = structured::fresh(&routing);
        let items: Vec<NewsItem> = batch.iter().map(|(_, i)| i.clone()).collect();
        let reply = structured::call(env, &routing, &prices, || {
            Outbound::build(Request::NewsQuarantine(&items, &routing), &ToolSet::default())
        });
        // A batch the tripwire stops is dropped like a failed reply, so one item that reads like vault data
        // doesn't hold back every later batch.
        let summaries = match reply {
            Ok(reply) => check(&reply, batch.len()),
            Err(Failed::Unreadable) => None,
            Err(Failed::Tripwire) => {
                give_up(batch, cache, env.now, &mut ran)?;
                continue;
            }
            Err(_) => return Ok(ran),
        };
        ran.calls += 1;
        match summaries {
            Some(all) => {
                for ((url, _), summary) in batch.iter().zip(&all) {
                    cache.put_summary(url, Some(summary), env.now)?;
                }
                ran.summarized += batch.len();
            }
            None => give_up(batch, cache, env.now, &mut ran)?,
        }
    }
    Ok(ran)
}

/// Remembers a batch as dropped: its items keep the publisher's summary and aren't sent again.
fn give_up(batch: &[(String, NewsItem)], cache: &Cache, now: i64, ran: &mut Ran) -> Result<()> {
    for (url, _) in batch {
        cache.put_summary(url, None, now)?;
    }
    ran.dropped += batch.len();
    Ok(())
}

#[cfg(test)]
mod tests;
