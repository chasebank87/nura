# Nura UI conventions: what the AI-agent spec has to fit

Repo root: `/Users/chase/.t3/worktrees/nura/nura-ai-spec-a1e923a0580aa7ea`. All references are `file:line`. Everything below was read from the files. Nothing was run in the app or checked on a device.

## 0. Conflicts with existing specs (flag these in the new spec)

- `openspec/changes/build-local-desktop-app/proposal.md:18` says to "Leave out an AI assistant…". Line 20 lists "AI" as out of scope.
- `openspec/changes/build-local-desktop-app/design.md:106` says "Nura reports stored app state and **is not an AI**."
- `openspec/changes/build-local-desktop-app/specs/network-privacy/spec.md:11` says "Every feature SHALL work without a network connection."
- The same spec at `:19` says "The app SHALL make no analytics, update, font, map, **AI** or plan request. No feature SHALL open a network connection." The CMS download already breaks the "plan request" part, as an opt-in feature (see §8).
- `:51`: logs must not contain record values or search text. `:75`: notifications carry no customer detail and no count.
- `openspec/config.yaml` context: "Plaintext customer data must never reach disk, logs or the network… Never show a simulated feature or a figure the app did not compute." Spec rule: "State error and empty behavior… Never specify a figure or status the app cannot compute from stored data." Task rule: "Every task names the test or observation that proves it done."
- `openspec/specs/` is empty. All specs are still under unarchived `openspec/changes/*`.
- The new spec needs delta specs that MODIFY `network-privacy` and `workspace` ("Companion character"). It also has to redefine "Nura" as two things: the mascot, which reflects state, and the agent.

## 1. The Nura beluga mascot

**Component:** `src/lib/nura/Nura.svelte`
- Moods: `happy | wave | joy | sleep | worry | think` (`:2`). Props: `key | cape | box | book | calendar | glass | wrench` (`:3`).
- Props on the component are `mood`, `prop` and `size` (default 120).
- Decoration only: the SVG is `aria-hidden="true"` (`:43`), and the comment says "Callers always show the same state as text" (`:8`).
- The whole SVG renders only when `prefs.show_nura` is on (`:42`).
- Size tiers: `size <= 64` is "still", with no breathe, tail or spout animation (`:24`, `:131`). `size >= 100` eyes follow the pointer, unless motion is off or Reduce Motion is on (`:25`, `:30-37`).
- Animations run only under `prefers-reduced-motion: no-preference` (`:123-130`): breathe, swish, blink, wave (3 cycles), spout and dream z's.
- In light mode a 4-way drop-shadow draws her outline (`:118-120`). The spout shows in every mood (`:89-90`).
- A "think" mood already exists. It fits "Nura is working on an answer".

**Scene wrappers**
- `src/lib/nura/Sea.svelte`: full-screen sea for boot and error states (`src/routes/+layout.svelte:45-47`).
- `src/lib/today/Scene.svelte`: Today hero with sky, coral and bubbles. The scenery plays twice and then rests, and only Nura keeps bobbing (`:68-76`). Copy goes full width when Nura is hidden (`:36-37`). On phones Nura scales to 0.72 and sits in the corner (`:58`).
- `src/lib/app/Hero.svelte`: section hero. `mood` shows Nura at 112px, and only on a section's main page (`:6`, `:23`). She is hidden when the page container is under 1000px (`:42-46`).
- `src/lib/app/Empty.svelte:8`: empty and error state with Nura at 130px, a title, detail and an action-button row.

**Settings (`show_nura`, `celebrations`, `motion`, `cards`)**
- Store: `src/lib/settings/prefs.svelte.ts:4-24`. `#take` sets `document.documentElement.dataset.motion` (`:22`).
- Rust: `src-tauri/src/records/settings.rs:19` (SWITCHES), `:82`, `:98` and `:112` (patch allow-list). Synced keys: `src-tauri/src/sync/classes.rs:272`.
- UI: `src/routes/settings/appearance/+page.svelte:17-21`:
  - "Show Nura": "Every status still appears as text. She stays on the lock page."
  - "Little animations": "Reduce Motion in … also turns these off."
  - "Celebrations": "When you finish something."
- Row pattern: Label, a muted detail with `aria-describedby`, a visible "On"/"Off" marked `aria-hidden`, and a Switch (`:32-38`). Saves go through `prefs.save`, and errors show as `toast.error(say(error))` (`:23-29`).

**Celebrations**
- `src/lib/today/burst.ts:6-28`: a confetti spray from an element, `pointer-events:none` and `aria-hidden`. It does nothing when celebrations are off, motion is off, or Reduce Motion is on. Duration: 480ms small, 1100ms big.
- Today (`src/routes/+page.svelte:29-41`, `:54`) bursts only when the last due task was just finished, and Nura's mood switches to `joy` for 1.4s.
- Other callers: `src/lib/scan/Review.svelte:229`, `src/lib/scan/People.svelte:266` and `src/routes/customers/scan/+page.svelte:99`.
- Spec rule (`workspace/spec.md:173-175`): no celebration on delete, export or damage. Motion limits: feedback under 500ms, celebrations under 1.5s (`:191`).

**Other places Nura appears**
- In the app chrome: sidebar brand at 40px (`Shell.svelte:244`) and the status island at 30px, `worried ? "worry" : "happy"` (`Island.svelte:40`).
- Unlock: sleeps, and holds a key while you type (`src/lib/vault/Unlock.svelte:53`).
- Scan flow: "think" while working (`src/lib/scan/Working.svelte:31`). Nura speaks in first person at `src/lib/scan/Match.svelte:100`: "I can't tell where the records begin…" and "Show me the columns…". This is the only first-person Nura voice found. Elsewhere she is third person ("Nura found their ink and looked twice", `src/lib/scan/Unread.svelte:47`).
- Reports: a 40px `joy` Nura rides the line chart (`src/lib/reports/LineChart.svelte:80`).
- Events: a "sleep" Nura on a cancelled event ticket (`src/lib/events/Ticket.svelte:23`).
- Full list: grep `<Nura` in `src/`. The design rationale is `openspec/changes/build-local-desktop-app/design.md:106`. Rejected mascot designs are in `mascots.html` in the same folder.

## 2. Beluga press (`src/app.css:131-173`)

- `--ease-blubber` is a damped spring: `cubic-bezier(0.3,1.6,0.5,1)` as fallback, or a `linear()` spring when supported (`:137`, `:156-160`).
- Pressable selector: `button, [role=button], [role=tab], [data-slot=button], nav a, summary`. These get `transform-origin: 50% 100%` and `transition: scale .5s var(--ease-blubber)` (`:161-164`). On `:active` and not disabled, `scale: 1.015 0.93`, so the control sinks and doesn't shrink (`:165-167`). It uses the `scale` property so it adds to any existing `transform`.
- Reduce Motion: duration 0 (`:168-172`).
- With `data-motion="off"` or reduced motion, `:is(:active,[data-press]) { scale: none }` (`:416-418`, `:434-436`).
- Touch:
  - `:active` scaling is disabled, and the press comes from a `data-press` attribute that `src/lib/app/touch.ts` sets (`app.css:457-467`).
  - `touch.ts:8-10` repeats the PRESSABLE list and holds the press for at least 90ms.
  - Pointercancel or scroll lifts it (`touch.ts:44-60`).
- Buttons get a soft lower edge, an `inset 0 -3px 0` shadow that drops on press (`app.css:342-357`).
- Custom pressables reuse the transition: `scale 0.5s var(--ease-blubber)` (`Shell.svelte:301`, `:355`, `:362`; `Island.svelte:57`).

## 3. Pebbles

- Tokens are uneven border-radius blobs, `--pebble-1..4` (`app.css:138-142`). The comment says: "uneven circles for small round things. Neighbours use different ones, and hover morphs to another."
- Where they are used:
  - Narrow-window rail nav icons: 1/3/4 by `nth-of-type`, 2 when current or hovered (`Shell.svelte:326-333`). The sliding pill becomes pebble-2 (`:326`).
  - Phone round buttons beside search: back is pebble-1, quick log is pebble-3 (`Shell.svelte:355-357`).
  - Palette pin button: pebble-3, with pebble-1 on hover (`Palette.svelte:135`, `:137`).
  - Setup step check marks cycle `var(--pebble-{(i % 4) + 1})` (`src/lib/today/Setup.svelte:65`).
- The radius change animates with `border-radius 0.4s ease-out`.
- For the spec: a Nura chat or "Ask Nura" button would be a small round control, so it should use a pebble, with a different pebble from its neighbours.

## 4. Tokens and motion

**Colour**
- Daylight is mauve, dusk is Catppuccin-Frappé-like (`app.css:8-63`).
- Semantic tokens: `--good`, `--warn`, `--info` and `--destructive`.
- Each section sets `--section` and `--section-soft` through `[data-section=…]` (`:65-82`), and the section colour becomes `--primary` and `--ring` (`:84`). `Shell.svelte:89` sets `data-section` on `<html>`, so dialogs and toasts take the section colour.
- There is no section colour for an AI surface yet. Today and Settings use the default `#8347b5` / `#ca9ee6`.

**Shape, shadow and type**
- `--radius: 1.25rem`, with derived sm through 4xl (`:106-112`).
- Font: `ui-rounded, system-ui` (`:87`).
- Shadows `--shadow-rest`, `--shadow-lift` and `--shadow-float` are brand-tinted. Dark mode uses an edge light instead (`:144-154`).
- `:focus-visible` is a 3px outline in the section colour (`:119-122`).

**Component classes** (`:175-358`)
- `.card`: radius 1.9rem, p-5. On a page under 500px: 1rem padding and radius 1.6rem (`:521-526`).
- `.lift`: hover rise.
- `.note`: soft section tint. `.note.bad` is the error variant.
- `.pill`, and `.segment` for mutually exclusive choices.
- `.bone`: loading skeleton with a sheen.
- Also `.select`, `.tick`, and the `.two` and `.split` layouts. Layouts use container queries on `page`, not the viewport.
- `.facts`: dl grid.
- `.panel`, `.problem`.
- `h1` is `text-3xl font-extrabold`. `h2` is `text-base font-extrabold`.

**Toasts and dialogs**
- Toasts are pills (`:360-385`).
- Dialogs: radius 2rem, spring entrance at 340ms, overlay `#2a1d45` at 22% (`:387-405`).

**Motion switches**
- The `data-motion="off"` global kill switch shortens animations to 1ms rather than removing them, so fade-ins still end visible (`:407-427`).
- `prefers-reduced-motion` does the same (`:428-446`).
- `.lift` adds `motion-reduce` overrides.
- Section loading skeletons appear only after 300ms, so fast loads never flash them (`src/lib/app/Section.svelte:34-35`).

## 5. Today page (`src/routes/+page.svelte`)

- **Scene** (`:62-66`):
  - Greeting h1: "Good morning!", "Good afternoon!" or "Good evening!" (`:43-46`).
  - A date line plus a computed summary, e.g. "2 tasks are overdue and 1 task is due today." or "Nothing is due today." (`:48-52`).
  - Buttons: "Log activity" (primary) and "New customer" (secondary).
  - Mood is `joy` when quiet or reacting, otherwise `wave` (`:54`).
- **`<Setup />`** (`src/lib/today/Setup.svelte`): the "Finish setting up Nura" card. It has a 44px Nura, "N of M done", a Hide button behind an Ask confirm, and an ordered list of steps with pebble check marks, each with up to two action buttons (`:52-81`). Step data comes from `src/lib/today/setup.ts`. An "AI setup" step would go here.
- **Notices** (`src/lib/settings/Notices.svelte`) show only on Today, above the page (`Shell.svelte:282`). They are `.note` sections with `aria-label`: backup warning with a worry Nura (`:46-55`), Touch ID re-enrol (`:56-64`), passphrase check (`:65-79`).
- **Body** is wrapped in `<Section from={now}>` (`src/lib/app/Section.svelte`). That handles loading skeleton, error card with Retry, and a stale-data note "Couldn't refresh this part." (`:17-30`). One failed section never takes the page down.
- **Cards**: a `.split` grid (1.7fr / 1fr from 52rem). Each card is `<section class="card" aria-labelledby=…>` with an `h2`.
  - Left column:
    - "Due today and overdue": a progress Ring (`src/lib/today/Ring.svelte`, `role="img" aria-label="{done} of {total} done today"`) and an "All tasks" button.
    - "Follow-ups in the next 7 days".
    - `Birthdays` (`src/lib/today/Birthdays.svelte`): "Birthdays and turning 65", which lists names client-side.
  - Right column:
    - "Coming up" (events).
    - `<Book />`, "Your book" (`src/lib/reports/Book.svelte:24-25`).
    - "Needs review".
  - When nothing is due: an `Empty` card, joy mood, "All caught up" (`:73-79`).
- List items use `.item`: radius 22px on the background colour, with a section-tinted hover (`:130-133`).
- Data comes from `src/lib/today/api.ts` (`today()`). The page refreshes through `keepFresh`.
- For the spec: an aggregate "Nura's insights" card fits as another `section.card` in the `.split` grid inside `Section`. It must state what it shows when it has no data or errors (config rule).

## 6. ⌘K command palette: it exists

- `src/lib/app/Palette.svelte`, opened from `Shell.svelte:285`, the search pill at `:278` (`<kbd>⌘K</kbd>`, hidden on phones `:353`), and `shortcuts.ts:7`.
- Shortcuts: `k` palette, `n` new, `s` save, `f` find, `,` settings, `z` undo, `l` log, plus `lock` from the iPad keyboard (`shortcuts.ts:4-7`). Meta only (`:11`).
- Item groups, in order (`Palette.svelte:47-55`):
  1. "For <record on screen>": context actions.
  2. "Pinned".
  3. "Recent".
  4. Search hits grouped by kind, from Rust `search` with a 90ms debounce (`:57-65`).
  5. "Actions": a static `commands` array of [title, href] (`:14-17`).
  6. "Clear recent".
  7. "Undo a change".
- With no matches it shows: "No matching records. You can still run an action below." (`:108`).
- ARIA: input `role="combobox"` with `aria-activedescendant`, `listbox` and `option`. Arrow keys move, Enter picks, ⌘P pins (`:81-95`, `:102-124`).
- On phones it is a full-height sheet with a Cancel button (`:146-160`).
- Spec requirement (`workspace/spec.md:29-47`) includes: "WHEN the user types an SSN or Medicare ID THEN search does not reveal that a match exists."
- Hook points for the spec:
  - Add an "Ask Nura" command to `commands`.
  - Or add a group that hands the typed text to the agent. The query text would then leave the device, so the privacy filter has to apply.
  - `memory.here` (`recents.svelte.ts`) provides record context ("For <name>").
- ⌘K is taken. A separate AI shortcut would need a free key. Already used: k, n, s, f, ",", z, l, plus p inside the palette.

## 7. Shell and layout (`src/lib/app/Shell.svelte`)

**Mac**
- A floating glass sidebar 220px wide, in groups: Work (Today, Tasks, Activities, Events), Book (Customers, Policies, Plans), Files (Documents, Reports), Vault (Settings) (`:193-199`). Lock is at the bottom.
- A sliding highlight pill (`:212-236`).
- At 1100px or less the sidebar becomes a 78px icon rail with pebble icons (`:320-335`).
- Page padding is 88px, or 56px at 1100px or less. Max width 1480px (`:312-314`).
- Top bar (`:276-281`): back (phones only), the search pill, quick log (phones only), and the status `Island` (`src/lib/app/Island.svelte`). Island is a pill with a Nura face and the vault or backup status in words. It opens a popover with facts and recent undos, and closes on Escape or a click outside.
- Section list: `src/lib/app/places.ts:2-5`. A new top-level section would need entries in `places`, `icons` (`Shell.svelte:34`), `groups` and the `data-section` colours in app.css.

**Compact (`max-width: 700px`, `Shell.svelte:347-371`)**
- The sidebar is hidden.
- A bottom tab bar holds Today, Customers, Tasks and Activity ("Activities" is shortened), plus More (`:201-203`, `:257-263`). It is glass, fixed, sits above the safe area, and hides while the soft keyboard is up (`data-soft-keys`, `:365`).
- More opens a 3-column grid sheet with the rest of the sections and Lock, over a scrim. It closes with Escape or a scrim tap, and focus returns to the More button (`:204-211`, `:264-274`).
- Back appears on pages deeper than a section root. Settings subpages are siblings, so they get none (`:37-38`, `:41-52`).
- A frosted strip sits under the status bar (`:360`).
- The search placeholder is "Search people, plans and files".
- Toasts move to `env(safe-area-inset-bottom) + 86px` on mobile so they clear the tab bar (`:288`).

**Dialogs**
- At 700px or less, every `[data-slot=dialog-content]` rises from the bottom as a sheet (`app.css:542-585`). Radius is `2rem 2rem 0 0`, and it uses `--vv-top` and `--vv-height` from `touch.ts` to sit above the keyboard.
- `dialog-footer` is a sticky button row with the main action last.
- On iOS, ⌘W closes the sheet or dialog on top (`Shell.svelte:122-124`).
- The QuickLog sheet (`src/lib/activities/QuickLog.svelte`) is a model for a non-modal-stacking sheet with drafts.
- For the spec: an AI chat on a phone fits as a bottom sheet over the page. The tab bar has no free slot (4 tabs plus More), so a top-bar pebble button next to search fits better, or an entry in More.

**Device helpers**
- `src/lib/app/device.ts`: `phone`, `ios`, `device` ("Mac"/"iPhone"/"iPad") and `here` ("this Mac"), used for wording.

## 8. Settings structure

- Index: `src/routes/settings/+page.svelte`. It has a Hero "Settings" with `mood="happy" prop="wrench"`, `SettingsNav` (pill row, scrolls sideways on phones, `src/lib/settings/SettingsNav.svelte`), Notices, and a grid of `.card.lift` tiles with name and detail.
- The grid has 3 columns. When the tile count is ≡1 mod 3 it uses 2 columns, or 5 on wide pages (`:21-24`). Version line at `:18`.
- Registry: `src/lib/settings/places.svelte.ts:4-15`. Ten entries of `[name, path, detail]`:
  - Security, Sync (shown only when iCloud is available, `:22-28`), Backup, Appearance ("Look, Nura and motion"), Plan types, Activity types, Reminders, Plan data, Trash, Storage.
- Today the build shows 9 tiles without Sync (≡0 mod 3, 3 columns) or 10 with Sync (≡1 mod 3, 2 or 5 columns). Adding an "AI" or "Nura assistant" tile makes 10 or 11. The layout comment at `+page.svelte:21` must be rechecked: 10 tiles uses pairs, 11 uses 3 columns.
- An AI section would be a new route `src/routes/settings/<name>/+page.svelte` plus a `places` entry.
- Keep the Appearance "Nura" card (`appearance/+page.svelte:54-57`) for the mascot only. Show Nura should not be overloaded with the agent switch.
- Shortcut: ⌘, goes to `/settings/security` (`Shell.svelte:144-145`).

**Opt-in network consent precedent (copy this pattern)**
- `src/routes/settings/plan-data/+page.svelte:53-77` and `:370-376`.
- The switch stays off until an `Ask` dialog titled "Download plan files from cms.gov?" with action "Turn on" lists the exact host (`HOST = "www.cms.gov"`, `src/lib/plans/download.ts:34`) and every request (`PAGES`, `FILES`). It says: "The requests hold no customer data: no names, ZIP codes, counties or plan choices… You can turn it off at any time, and your plan data stays."
- Turning it off says: "The download is off. Your plan data stays."
- Startup check: `Shell.svelte:70-75`.
- An OpenRouter consent dialog should use the same structure: the host, what is sent, what is never sent, and how to turn it off.
- Secrets have a precedent in the Security page and in protected fields with hide timers (`src/lib/customers/ProtectedFields.svelte:121-129`). The spec has to say where the OpenRouter API key is stored (unverified whether a Keychain helper exists; check `src-tauri`).

## 9. Accessibility patterns

- Spec: WCAG 2.2 AA, VoiceOver, 200% zoom, reduced motion, never colour alone (`workspace/spec.md:129-139`). Every action works from the keyboard (`:121-127`). Dialogs trap and restore focus, close with Escape, have names, and never stack (`:97-107`; `Ask.svelte:5`). No browser alert or confirm (`:111`). Progress shows after 300ms and double-submit is blocked (`:117-119`).
- Mascot and art are `aria-hidden`. The status is always also in text, and screen readers skip the character (`spec.md:186-187`).
- Island: on phones the words are visually hidden but still read (`Island.svelte:66-71`).
- Live regions: `role="status"` for drafts, notices and progress (e.g. `FormStatus.svelte:10`, `Keys.svelte:108`). `aria-live="polite"` for changing panels (`ProtectedFields.svelte:127`, `Devices.svelte:128`). `role="alert"` for load failures (`Section.svelte:18`, `:22`).
- An AI reply stream needs a deliberate live-region policy: announce once on completion, not every token. This is a spec decision; nothing in the code covers it yet.
- Sections use `aria-labelledby` pointing at their h2. `.sr-only` gives done state ("…, done" / "…, not done yet", `Setup.svelte:67`).
- After navigation, focus moves to `<main tabindex=-1>` (`Shell.svelte:100`, `:282`).
- Touch targets are 44pt minimum (`app.css:468-508`). Small round things get an invisible `::after` ring (`.reach`, `:500-508`). Inputs use 16px text to stop iOS zoom (`:479-488`). ⌘ hints are hidden until a hardware keyboard is used (`:509-512`; `touch.ts` sets `data-keyboard`).
- Chips pair colour with a dot and a label: "A second cue besides colour" (`src/lib/app/Chip.svelte:11-13`).
- Icons come from `@lucide/svelte`, always `aria-hidden` next to a text label or `aria-label`.

## 10. Copy voice

There is no style-guide file in the repo: no AGENTS.md or CLAUDE.md, and grep for tone or voice in `.md`/`.yaml` found nothing. `openspec/config.yaml` and `design.md:108` set the rules: "Deletion, export, damage and credential screens stay calm. No gradients on controls, splash delay, emoji icons or filler statistics." Code comments are written in the same plain voice.

What the code shows:
- **Plain, short, declarative sentences.** Second person "you"; Nura in third person ("Nura will connect only to…", "Nura tries to remove it again at the next unlock"). Contractions are fine ("didn't", "can't").
- **Errors say what happened and what was not changed** (`src/lib/app/call.ts:17-52`):
  - "Something went wrong and nothing was changed."
  - "This changed somewhere else, or it would duplicate another record. Nothing was overwritten."
  - "This doesn't look right. Check it and try again."
- **Retry copy:** "This part didn't load" with a "Try again" button. "Couldn't refresh this part." "These settings didn't load." (`Section.svelte`, `appearance/+page.svelte:60`).
- **Search:** "Search didn't work. Change the words to try again." (`Palette.svelte:108`).
- **Empty states** are friendly and factual: "All caught up", "Nothing else is due. You finished 3 tasks today.", "Nothing needs you right now." (`+page.svelte:75`), and "No birthdays in the next two weeks, and nobody turns 65 in the next six months." (`Birthdays.svelte:35`).
- **Toasts:** a past-tense outcome plus Undo (`call.ts:84-87`), e.g. "Undone: …", "There is nothing to undo since you unlocked."
- **Dialogs:** the title is a question, the action button is a verb ("Hide", "Turn on", "Replace data"), and the detail states the consequence: "It won't come back. You can still do each step from Settings and Customers." (`Setup.svelte:81`).
- **Exclamation marks** appear only in the greetings.
- **Counts** use the `plural()` and `day()` helpers from `src/lib/app/format.ts`, with "And N more." for overflow.
- **Device wording** uses `here` ("this Mac"/"this iPhone"), and action words come from `device.ts` ("Share" vs "Choose where to save").
- The global `unslop` rule (user instructions) also applies to any UI copy the spec proposes.

## 11. Components available

- `src/lib/components/ui`: button, card, checkbox, dialog, input, label, sonner, switch, tabs, textarea. There is no sheet, drawer, popover or scroll-area. The phone sheet is the dialog restyled by CSS.
- App components in `src/lib/app`:
  - `Ask` (confirm dialog)
  - `DeleteAsk`
  - `Empty`
  - `Hero`
  - `Section` (load, error, stale)
  - `Island`
  - `Chip`
  - `Field`
  - `FormStatus`
  - `Pick` (custom select)
  - `DataList` (cards and table)
  - `SavedViews`
  - `PinButton`
  - `Review`
  - `MoreFilters`
- Helpers: `Loaded` (`load.svelte.ts`), `form.svelte.ts` (drafts, close-guard), `call`, `act` and `offerUndo` (`call.ts`).