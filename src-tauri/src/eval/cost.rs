//! What a session costs, for each row of spec §12.6, measured on the synthetic book from the usage OpenRouter
//! reports on every reply. The month is projected from the measured rows.

use std::path::Path;

use chrono::{Days, NaiveDate};

use super::run::{Runner, Usage};
use crate::{
    ai::sent::Db,
    error::Result,
    records::market::{Cache, NewsItem, Tags},
};

/// One row of the table.
#[derive(Debug, Clone, PartialEq)]
pub struct Measured {
    pub activity: &'static str,
    pub calls: usize,
    pub usage: Usage,
    /// The spec's planning estimate at Haiku 5.5 prices.
    pub estimate: &'static str,
}

/// The five questions of a typical chat.
pub const SESSION: [&str; 5] = [
    "How big is my book and how did it change this year?",
    "Where are my clients concentrated?",
    "Which carriers am I most dependent on?",
    "How's retention compared to last year?",
    "What's the MA penetration in my top county?",
];

/// The news items a week brings, as §12.6 plans for.
pub const NEWS_A_WEEK: usize = 60;

/// How a month of daily use is projected: a chat session each working day, a digest and a week of news
/// each week, and a web research question each week.
pub const SESSIONS_A_MONTH: f64 = 22.0;
pub const WEEKS_A_MONTH: f64 = 4.3;
pub const SEARCHES_A_MONTH: f64 = 4.0;

/// Adds invented news items to the cache until it holds `NEWS_A_WEEK` from the past week.
pub fn fill_news(folder: &Path, today: NaiveDate) -> Result<usize> {
    let cache = Cache::open(folder)?;
    let since = today.checked_sub_days(Days::new(30)).unwrap_or(today);
    let have = cache.news(None, since)?.len();
    let items: Vec<NewsItem> = (have..NEWS_A_WEEK)
        .map(|n| NewsItem {
            source: if n % 2 == 0 { "cms_newsroom" } else { "federal_register" }.into(),
            kind: if n % 2 == 0 { "press_release" } else { "NOTICE" }.into(),
            url: format!("https://www.cms.gov/newsroom/synthetic/week-{n}"),
            title: format!("Synthetic Medicare notice {n} on plan year 2027 operations"),
            published: today.checked_sub_days(Days::new((n % 7) as u64)).unwrap_or(today),
            summary:
                "Synthetic: CMS describes a routine operational update for Medicare Advantage and Part D \
                      sponsors, with dates and the offices to contact."
                    .into(),
            effective: None,
            comments_close: None,
            tags: Tags::default(),
        })
        .collect();
    cache.put_news(&items, today)?;
    Ok(have.max(NEWS_A_WEEK))
}

impl<D: Db> Runner<'_, D> {
    fn measured(&self, from: usize) -> (usize, Usage) {
        let sent = self.transport.since(from);
        let mut usage = Usage::default();
        let chats: Vec<_> = sent.iter().filter(|s| s.is_chat()).collect();
        for s in &chats {
            usage.add(s.usage);
        }
        (chats.len(), usage)
    }

    /// Measures each §12.6 row. The news row adds invented items to the cache first.
    pub fn costs(&self) -> Result<Vec<Measured>> {
        let day = self.today;
        let mut rows = vec![];

        let from = self.transport.count();
        if let Some(talk) = self.start(SESSION[0], day) {
            for q in &SESSION[1..] {
                self.follow_up(&talk, q, day);
            }
        }
        let (calls, usage) = self.measured(from);
        rows.push(Measured {
            activity: "Typical chat (5 questions)",
            calls,
            usage,
            estimate: "15 calls, ~120k in, ~3k out, ~$0.014",
        });

        let from = self.transport.count();
        self.narrate(day);
        let (calls, usage) = self.measured(from);
        rows.push(Measured {
            activity: "Weekly digest narration",
            calls,
            usage,
            estimate: "1 call, ~8k in, ~1k out, ~$0.001",
        });

        if let Some(folder) = &self.folder {
            fill_news(folder, day)?;
        }
        let from = self.transport.count();
        self.quarantine(day);
        let (calls, usage) = self.measured(from);
        rows.push(Measured {
            activity: "News quarantine, 60 items a week",
            calls,
            usage,
            estimate: "6 calls, ~60k in, ~6k out, ~$0.009",
        });

        let from = self.transport.count();
        if let Some(talk) = self.start("Any news on Humana leaving counties in Ohio?", day) {
            self.search(&talk, day);
        }
        let (calls, usage) = self.measured(from);
        rows.push(Measured {
            activity: "Web research, one question",
            calls,
            usage,
            estimate: "1 + up to 3 searches, ~10k in, ~1k out, ~$0.03 at most",
        });

        rows.push(month(&rows));
        Ok(rows)
    }
}

/// The month projected from the four measured rows.
pub fn month(rows: &[Measured]) -> Measured {
    let weights = [SESSIONS_A_MONTH, WEEKS_A_MONTH, WEEKS_A_MONTH, SEARCHES_A_MONTH];
    let mut usage = Usage::default();
    let mut calls = 0.0;
    for (row, w) in rows.iter().zip(weights) {
        usage.prompt += (row.usage.prompt as f64 * w).round() as u64;
        usage.completion += (row.usage.completion as f64 * w).round() as u64;
        usage.cost += row.usage.cost * w;
        calls += row.calls as f64 * w;
    }
    Measured {
        activity: "A month of daily use (projected)",
        calls: calls.round() as usize,
        usage,
        estimate: "~$0.50 to $1.00",
    }
}

/// The cost table as Markdown, measured next to the estimate.
pub fn table(model: &str, rows: &[Measured]) -> String {
    let mut out = format!(
        "Model `{model}`.\n\n| Activity | Calls | Tokens | Measured cost | Estimate (§12.6) |\n|---|---|---|---|---|\n"
    );
    for r in rows {
        out.push_str(&format!(
            "| {} | {} | {} in, {} out | ${:.4} | {} |\n",
            r.activity, r.calls, r.usage.prompt, r.usage.completion, r.usage.cost, r.estimate
        ));
    }
    out
}
