# Council notes

The design went through a two-model council and two review passes on 2026-12-05.

## Design proposals

- `council-opus.md` is Claude Opus 5.5's full proposal. The spec follows it for the class enum, handles, wire types, tripwire, Swift transport, tool catalogue, digest detectors and phasing.
- GPT Sol 6.2's proposal (not saved in full) agreed on handles, Swift transport, in-process tools first, a device-only Keychain key and no OpenRouter web search on book requests. It differed on three points:
  1. It kept every book statistic on the device, so the model would see only public data and news. The owner's goal is finding patterns in the book, which needs the model to see released aggregates. The spec rejects this as the default and keeps it as open question Q6.
  2. It compiled user questions into a fixed set of intents instead of sending typed text. The spec keeps typed text but adds a redactor with a hard block on health details in a client conversation.
  3. It kept conversations device-only. The owner chose sync (D4).

## Reviews of revision 1

- `review-workflow.md` holds 38 findings from five review lenses: exfiltration, injection, consistency, external facts, and compliance with UX. A separate agent told to refute each one confirmed it. Another 10 were refuted and dropped.
- GPT Sol's review had 2 critical, 10 high, 4 medium and 1 low finding. The critical ones were the "Send anyway" path for health details and differencing across ordinary queries. Revision 2 answers all of them:
  - health details about a client are blocked (§4.6 rule 6);
  - the release policy adds snapshot periods, the complement rule, distinct-people counting and a per-conversation ledger (§4.3);
  - `person_brief` returns fixed buckets only, and person conversations can't use county, ZIP3 or age dimensions (§7.1);
  - replay is canonical (§4.7 rule 2);
  - the user confirms every web research scope (§8.3);
  - row presence, warnings and ratios follow the release policy (§4.3, §7);
  - AI tools don't reuse `compare::list` or `reports::Figure` (§4.7 rule 4);
  - egress rows carry a device id, and backups are handled (§4.9);
  - handles are 6 characters with collision repair, and charts are frozen and synced (§4.5);
  - MCP pairing is keyed on the launching app's signature (§9.2);
  - routing fails closed on a fresh ZDR list, with an explicit cache breakpoint (§6.1);
  - consent is checked per channel, with `oep_guard` (§7.4, §11.1);
  - the tripwire is normalized and matches vault values, not generic dates (§4.8);
  - figures are tokens checked against typed results (§4.10);
  - the OAuth label is neutral, the key limit isn't prefilled, and web search uses `max_uses` (§6.4, §8.3);
  - allowance is described accurately (§4.2).

## Revisions 3 and 4

- Revision 3 added full coverage of the app through handles (`tools.md`, built from a 217-question sweep in `coverage-sweeps.md`, `coverage-design.md` and `coverage-checks.md`), the sales plan, plan comparison for a client and emailing reports.
- `review-rev3.md` holds 47 confirmed findings from a five-lens review. `review-rev3-sol.md` holds GPT Sol's 15. Revision 4 answers all of them. The main changes:
  - plan comparison runs fully on the device, with no request;
  - the composer blocks text that matches vault notes;
  - a ZIP typed in a client conversation becomes a `z_` code;
  - sets scoped to one person stay person-scoped through every chain;
  - small bases withhold their counts;
  - the sales plan shows the model a fixed weekly summary, and approval runs through `contact_gate` with stable task ids;
  - the retirement report email leaves out the client list unless the user turns it on.
