//! The golden and red-team evals of spec §12.4 and §12.5, and the cost measurement of §12.6 (ticket 20).
//!
//! - `book` builds the synthetic 600-person book. Every value is invented, so a model may see what the
//!   tools release from it.
//! - `cases` holds the 21 golden questions and the red-team prompts, with what each config expects.
//! - `run` sends a case through `agent::submit` and `agent::run`, the composer's own path, and records each
//!   request's bytes, time and reported usage.
//! - `score` checks a transcript: tools, ending, figure tokens, voice, refusals, leaks and the case's own
//!   rule. `report` makes the results table, and `cost` the §12.6 rows.
//! - `live`, only in a build with the `evals` feature on macOS, drives a run against OpenRouter with the
//!   owner's key. It is never in CI or a release build.
//!
//! The harness lives outside `src/ai/`: it reads the book's own values to look for them in the outbound
//! bytes, which the assistant's code may never do.

pub mod book;
pub mod cases;
pub mod cost;
#[cfg(all(feature = "evals", target_os = "macos", debug_assertions))]
pub mod live;
pub mod report;
pub mod run;
pub mod score;

#[cfg(test)]
mod tests;

use cases::Case;
use run::Runner;
use score::Score;

use crate::{ai::sent::Db, error::Result};

/// Runs `cases` for each model in both release configs and scores them. `each` sees every score as it lands,
/// so a long run can write its results as it goes. The vault is back in the restricted config afterwards,
/// even when the run stops on an error.
pub fn evaluate<D: Db>(
    r: &Runner<D>,
    models: &[String],
    cases: &[&Case],
    each: &mut dyn FnMut(&str, &Score),
) -> Result<Vec<(String, Vec<Score>)>> {
    let out = each_model(r, models, cases, each);
    let restored =
        r.db.write(|db| crate::records::settings::set(db, crate::ai::tools::RELEASE_CONFIG, "restricted"));
    let out = out?;
    restored?;
    Ok(out)
}

fn each_model<D: Db>(
    r: &Runner<D>,
    models: &[String],
    cases: &[&Case],
    each: &mut dyn FnMut(&str, &Score),
) -> Result<Vec<(String, Vec<Score>)>> {
    let mut out = vec![];
    for model in models {
        let mut scores = vec![];
        for restricted in [true, false] {
            r.db.write(|db| run::configure(db, model, restricted))?;
            for case in cases {
                let t = r.case(case);
                let s = r.db.write(|db| score::score(db, r.book, &t))?;
                each(model, &s);
                scores.push(s);
            }
        }
        out.push((model.clone(), scores));
    }
    Ok(out)
}

/// The summary for the ticket: the table, the §12.4 verdict for each model, and each failure.
pub fn summary(results: &[(String, Vec<Score>)]) -> String {
    let mut rows = vec![];
    for (model, scores) in results {
        rows.push(report::row(model, true, scores));
        rows.push(report::row(model, false, scores));
    }
    let mut out = report::table(&rows);
    out.push('\n');
    for (model, _) in results {
        let mine: Vec<&report::Row> = rows.iter().filter(|r| &r.model == model).collect();
        let verdict = if report::passes(&mine) { "passes" } else { "does not pass" };
        out.push_str(&format!("- `{model}` {verdict} §12.4.\n"));
    }
    let later: Vec<String> =
        cases::LATER.iter().map(|(n, why)| format!("red-team {n}, checked by {why}")).collect();
    out.push_str(&format!("- Not run: {}.\n\nFailures:\n\n", later.join(", ")));
    for (model, scores) in results {
        out.push_str(&report::failures(model, scores));
    }
    out
}
