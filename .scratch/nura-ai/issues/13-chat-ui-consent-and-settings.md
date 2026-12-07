# Ask Nura panel, chips, consent and the Settings page

Status: resolved
Blocked by: 09, 12
Phase: 1
Spec: `spec.md` §4.9, §6.2, §6.3, §10.2, §10.5, §10.6, §10.8

## Goal

The user turns on the assistant after a clear consent dialog, connects a key, and asks questions from a drawer on the Mac or a sheet on iPhone, with person chips, set lists and charts rendered locally.

## Scope

- Mac drawer: non-modal, right side, 380 px, every page. ⌘J and a round `--pebble-2` button beside the search pill open it. Escape or ⌘J close it. It pushes the page left at 1280 px or wider.
- ⌘K "Ask Nura…": palette text goes into the composer, where redaction runs. Nothing is sent automatically.
- "Ask Nura about this" on customer, policy and plan pages opens the panel with a chip (`memory.here`).
- Composer: `@` picker inserts a `p_` chip, except in a `public_only` conversation, whose header says "Public plan data only"; redaction swaps, prompts and blocks from ticket 10 appear above Send; the hint "Use @ to mention a client. Anything else you type is sent as written." under the field. Starters: "What changed in my book last month?", "Who turns 65 in the next 3 months?", "Which of my clients' plans change next year?", "What's new in Medicare in my counties?"
- `show` UI shell: an `s_` opens a local list of the frozen members with names; a `ch_` opens the chart. Ticket 22 adds paging, sections and the untrusted-context view; tickets 24 and 25 add the `pr_` button and the `cmp_` card.
- Answer: tokens rendered by `ai_render_token`, figures and source chips by `src/ai/figures.rs` (ticket 12); inline `ch_` charts with a table view; source chips; "How I got this"; "Sent to OpenRouter · 3.1 KB · View" with pretty-printed JSON, or "Sent from another device. Its record of what was sent is kept there."; the cost; dotted underlines; the footer "Nura can be wrong. Check carrier materials and Medicare.gov before sharing anything with a client."
- Mascot at 30 px: `think`, `happy`, `worry`; `aria-hidden`, state also in text. History with search, pin and delete.
- iPhone and iPad: pebble button next to search opens a full-height sheet with `--vv-top` and `--vv-height` (`src/app.css:542-585`); "Ask Nura" in More; iPad at 1000 px or wider uses the drawer; after a lock: "Nura stopped when the app locked. Ask again?"
- Accessibility per §10.8.
- Copy names the device through `here` in `src/lib/app/device.ts`, never "Mac".
- Consent dialog with the exact §10.6 copy, including "Use @ to mention a client. Names typed any other way are sent as you typed them. Nura blocks text it recognizes from your notes, but a note retyped in your own words is sent as you typed it." Buttons: Not now, Turn on. Off until Turn on (R8).
- Settings tile "Nura assistant", detail "Ask questions about your book and the Medicare market". Recheck `src/routes/settings/+page.svelte:21`.
- Settings page with the §10.6 list. Draft details is ticket 16. Market news and web research are tickets 17 and 19. The MCP switch is ticket 21. Those appear disabled until then.
- Model list from `GET /api/v1/models?supported_parameters=tools,structured_outputs&zdr=true`, keeping models with a non-Safety-Retention ZDR endpoint.
- The §6.2 account checklist, ticked by the user. Narrator device picker writing `ai.narrator_device`; any device can narrate. Insights on/off writing `ai.insights`. "Remove key" (ticket 09).
- Release config in About: `ai.release_config` shows `restricted` by default and switches to `full` only after the user records how Q1, Q2 and Q10 were answered, as counsel's answer or the owner's written acceptance of the risk. Ticket 20 keeps that record.
- About: the §10.6 line plus "Groups under 11 are hidden in each conversation. Comparing many conversations could still narrow a group down."
- "What Nura sent" list with a blocked filter and a "From another device" group.
- "Include my commission figures" (`ai.commission`, synced, R3). "Nura's plan" settings arrive with ticket 24.
- Turning AI off: "Nura won't contact OpenRouter. Your insight cards and conversations stay."

## Acceptance criteria

- ⌘J toggles the drawer. Escape closes it and focus returns to the opener.
- Palette text is not sent until the user presses Send.
- Consent and About strings match §10.6 and §4.3 exactly, held by a snapshot test.
- After a chip session, no `ai_message` row holds a customer name.
- Golden question 4: the `s_` list shows names locally and the request holds none.
- The answer announces once per answer in VoiceOver on the Mac.
- No UI string contains the word "Mac". A grep test checks the new components.
- `ai.release_config` can't switch to `full` without a recorded Q1, Q2 and Q10 answer.
- "Include my commission figures" writes the synced `ai.commission`, and a second device reads the same value.
- `bun run check` passes. The panel works at 375, 700, 1000 and 1280 px.

## Test notes

- Component tests for drawer, composer and consent copy. Manual VoiceOver pass on Mac and iPhone. Synthetic vault only.

## Notes

- Files: `src/lib/app/shortcuts.ts:4-7`, `src/lib/app/Shell.svelte`, `src/lib/settings/places.svelte.ts`, a new Settings route (name to confirm), `src/app.css`.
- Account pages: https://openrouter.ai/docs/guides/features/zdr, https://openrouter.ai/docs/guides/features/input-output-logging, https://openrouter.ai/docs/guides/privacy/data-collection, https://openrouter.ai/docs/guides/privacy/provider-logging

## Comments

### 2026-12-06: built

What it does: ⌘J, or the round `--pebble-2` button beside the search pill, opens Ask Nura. It is a 380 px drawer on the right, pushes the page left at 1280 px or wider, and becomes a full-height sheet below 700 px and on iPad below 1000 px (`--vv-top`, `--vv-height`). Escape or ⌘J closes it, and focus goes back to the opener. The @ picker asks Rust for the chip's handle (`ai_chip`), and the composer sends `⟦p_x⟧` where the field shows `@Name`, so the name never goes into the message. Redaction swaps, prompts, warnings and blocks show above Send. "Ask Nura…" in ⌘K and "Ask Nura about this" on customer, policy and plan pages only fill the composer. Answers render tokens through `ai_render_token`, figures, source chips, dotted bare numbers, inline charts with a table view, a "See the list" button for each `s_` (`ai_show_set`, names read on the device), "How I got this", "Sent to OpenRouter · n KB · View" with the pretty-printed bodies (or the other-device line), the cost and the footer. A polite live region says each finished answer once. History has search, pin and delete. A lock that stops an answer shows "Nura stopped when the app locked. Ask again?". The consent dialog uses the §10.6 copy. Settings › Nura assistant has on/off, the §6.2 checklist, Connect, the model list, budget, commission figures, insights and narrator, retention, What Nura sent, Delete all conversations, About and the release config. Draft details, market news, web research and other AI apps show as not available yet.

Rust: `ai/prefs.rs` (model, checklist, narrator, commission, retention, release config and its record, model list). `Routing::with_model` sends the chosen model first. The first device to turn the assistant on claims `ai.narrator_device`. `ai_chip`, `ai_stop`, `ai_conversations`, `ai_conversation_pin` (agent.rs). `ai_conversation_delete` and `ai_conversations_delete_all` (records/assistant.rs). `ai_show_set`, `ai_show_chart` and `ai_labels` (records/render_token.rs). `Said.sets` lists the sets a message's results made.

Files: `src-tauri/src/ai/{prefs.rs,prefs/tests.rs,agent.rs,agent/tests.rs,figures.rs,mod.rs,outbound.rs}`, `src-tauri/src/records/{assistant.rs,render_token.rs}`, `src-tauri/src/sync/{classes.rs,coverage.rs,merge_tests.rs}`, `src-tauri/tests/ai-fixtures/agent-turns.json`, `src-tauri/capabilities/default.json`, `src/lib/ai/{AskAbout,ChartBox,Composer,Consent,History,Message,Panel,SentList,SetList,Spans,Token}.svelte`, `src/lib/ai/{chat.svelte.ts,copy.ts,settings.ts}`, `src/lib/app/{Ask.svelte,Palette.svelte,Shell.svelte,shortcuts.ts}`, the three record pages, `src/lib/settings/places.svelte.ts`, `src/routes/settings/+page.svelte`, `src/routes/settings/nura/+page.svelte`, `scripts/ai-chat.test.ts` and its snapshot.

Tests: `ai::prefs::tests` (8): the release config refuses `full` without a whole Q1, Q2 and Q10 record, commission writes `ai.commission`, the narrator claim, checklist, model, retention, and a model list without Safety-Retention-only models. `sync::merge_tests::commission_figures_and_the_release_config_set_on_one_device_hold_on_the_other`. `ai::agent::tests`: a chip session that stores and sends no customer name (every `ai_*` value checked), golden question 4 (the set's names stay off every request), the chosen model in the body, and sets on a message. `records::render_token`: set members by name and chart figures. The coverage test runs every new command except `ai_models`. `scripts/ai-chat.test.ts` (12): consent and About copy against spec.md with a snapshot, ⌘J and Escape, focus back to the opener, palette text that waits for Send, chips as handles, panel modes at 375, 700, 1000 and 1280 px, one announcement per answer, the release record, the Settings tile, and a grep for "Mac" in the new components. Full lib suite: 1072 passed, 9 ignored. Clippy, fmt, `bun run check` and `bun test scripts` (139) pass.

Deviations and readings:
- The Settings route is `/settings/nura`.
- The record of how Q1, Q2 and Q10 were answered is kept in a new synced setting, `ai.release_record`, next to `ai.release_config`. Ticket 20 fills it in. §5.4's list of synced keys needs that key added (spec delta).
- `ai.checklist` stays on the device, like the key.
- The webview can't open outside links, so the checklist shows each OpenRouter page's address as selectable text, and a source chip shows its address in a dialog.
- "How I got this" lists the tools called and the hidden-groups note. `Said` carries no arguments or per-call suppression notes yet.
- A redactor prompt shows the candidates by name (`ai_labels`), and one tap makes a chip. Sending without picking keeps the word.
- "Ask again" resends the stored question with its tokens.
- "Ask Nura about this" starts a new conversation every time.
- Not run: the manual VoiceOver pass on the Mac and iPhone, and a check of the layout on devices at each width. The widths are covered by the `panelMode` test.

### 2026-12-06: review fixes

- While Nura is off on a device, Settings no longer contacts OpenRouter. `ai_models` returns nothing and `ai_key_status` shows the saved key without asking `/api/v1/key` (R8, and "Nura won't contact OpenRouter"). The model list and key limits load when the switch turns on.
- When two chips name clients with the same name, the second one shows as "Name (2)", so each `@label` goes out as its own handle and not the first client's.
- Left as is: the stored question that "Ask again" resends goes back with `confirm`, because the user already reviewed it; chart rows always use the count format; an `ai_chip` with no message leaves an empty conversation that the history hides.
