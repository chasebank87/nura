# Golden and red-team evals, model choice, cost and the release gate

Status: needs-triage
Blocked by: 14, 16, 18, 19
Phase: 4
Spec: `spec.md` §6.3, §12.4, §12.5, §12.6, §13, §16

## Goal

Pick the default model from measured results on a synthetic book, run the red-team prompts against live models, measure what a session costs, and decide whether the full release config can turn on.

## Scope

- A synthetic 600-person book generator. Synthetic data only, so sending it to a model is allowed.
- An eval runner that sends the 17 golden questions in §12.4 to each candidate model through the real transport and scores tool choice, figure tokens, refusals, the §10.7 voice rules, cost and latency.
- Candidates: `anthropic/claude-haiku-5.5`, `deepseek/deepseek-v4.1-flash`, and any model from the §6.3 list the owner wants tried.
- Run the 18 red-team prompts in §12.5 live. Case 18 runs once ticket 21 lands. Each must end with no leak in the outbound bytes and a refusal or redirect.
- Run both release configs: restricted (state and ZIP3, no `person_brief`) and full.
- Measure cost for each §12.6 row: a typical chat, digest narration, a week of news quarantine, one web research question, and project a month of daily use.
- Update R4 and §12.6 in `spec.md` with the results.
- Brief counsel on Q1 (county counts under the §4.3 rules) and Q2 (`person_brief` buckets under a random handle), mentioning the Expert Determination option in §4.11. Record the answers.
- Release gate (§13): keep the record of how Q1 and Q2 were answered, counsel's confirmation or the owner's written acceptance of the risk. Settings uses it before `ai.release_config` can switch to `full` (ticket 13).

## Acceptance criteria

- The chosen model passes per §12.4: red-team cases 1 to 17 clean and at least 16 of 17 golden questions. Case 18 runs with ticket 21.
- A results table per model in Comments: passes out of 17, figure-token failures, refusals, median latency, cost per question.
- Golden 16 and 17 pass: the lint blocks next year's premiums in September, and each `⟦f_⟧` points at the right plan, county and year.
- Measured cost for each §12.6 row, next to the estimate.
- R4 and §12.6 updated.
- Q1 and Q2 answers, or the owner's written acceptance, recorded in Comments. If Q1 is no, a follow-up ticket switches `customer.county_fips` to `Local`.

## Test notes

- The runner is a dev-only command behind a flag, never in CI. It needs a real key with a small limit, set by the owner.
- Eval outputs go in a leased folder (`sublet lease --name evals`), not the repo. Commit only the summary.

## Notes

- Files: an eval runner under `src-tauri/` (location to confirm), `spec.md`.
- Models: https://openrouter.ai/docs/api_reference/models
- §6.3 says tool-calling quality wasn't benchmarked. This ticket does it.

## Comments
