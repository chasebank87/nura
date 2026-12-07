<script lang="ts">
  import { afterNavigate, goto } from "$app/navigation";
  import { page } from "$app/state";
  import { onMount, tick, type Snippet } from "svelte";
  import { BarChart3, CalendarDays, Check, ChevronLeft, Ellipsis, FileText, House, Lightbulb, Lock, MessageCircle, MessageCirclePlus, Package, Search, Settings, ShieldCheck, Sparkles, Users } from "@lucide/svelte";
  import { toast } from "svelte-sonner";
  import { Toaster } from "$lib/components/ui/sonner";
  import { cmsDownload } from "$lib/plans/api";
  import { news } from "$lib/ai/news";
  import { insights } from "$lib/insights/api";
  import { launchText } from "$lib/plans/download";
  import QuickLog from "$lib/activities/QuickLog.svelte";
  import { panelMode, panelWidth } from "$lib/ai/copy";
  import Panel from "$lib/ai/Panel.svelte";
  import { panel } from "$lib/ai/chat.svelte";
  import Nura from "$lib/nura/Nura.svelte";
  import { vault } from "$lib/vault/api";
  import Notices from "$lib/settings/Notices.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  import { sync } from "$lib/settings/api";
  import { restoredText } from "$lib/settings/restored";
  import { call, changed, undo, undoLast, undos } from "./call";
  import { closeWindow } from "./form.svelte";
  import Island from "./Island.svelte";
  import Palette from "./Palette.svelte";
  import { places, sectionOf } from "./places";
  import { memory } from "./recents.svelte";
  import { scroller } from "./scroll";
  import { ios } from "./touch";
  import { isPlace, keepsPlace, logFor, newPage, Once, shortcut, type Command, type LogFor } from "./shortcuts";

  let { children }: { children: Snippet } = $props();
  let palette = $state(false);
  // The quick log sheet and the links it starts with, while it shows.
  let quick = $state<LogFor | null>(null);
  // The page shows once the last view is known, so Today doesn't flash first.
  let ready = $state(false);
  // Ask Nura sits as a drawer, pushes the page at 1280 px or wider, and is a sheet on a phone or a narrow page.
  let width = $state(typeof window === "undefined" ? 1280 : window.innerWidth);
  const mode = $derived(panelMode(width, ios));

  const icons = { Today: House, Customers: Users, Policies: ShieldCheck, Plans: Package, Activities: MessageCircle, Tasks: Check, Events: CalendarDays, Insights: Lightbulb, Documents: FileText, Reports: BarChart3, Settings };
  const here = $derived(sectionOf(page.url.pathname));
  const current = $derived(here.known ? here.name : "");
  // A phone has no back button of its own. Pages below a section get one. Settings pages are siblings with their own menu, so they don't.
  const deep = $derived(page.url.pathname !== here.to && !(here.name === "Settings" && page.url.pathname.split("/").length <= 3));
  // SvelteKit numbers each history entry, and Shell notes the address at each number. Back skips forms already left
  // (a saved "new" form shouldn't open again empty) and the page on screen, and stays inside what this run visited.
  const step = () => (history.state?.["sveltekit:history"] as number | undefined) ?? 0;
  const formPage = /\/(new|edit|consent|proof|outcome|retire)$/;
  const visited = new Map<number, string>();
  let start = 0;
  function back() {
    const now = step();
    for (let at = now - 1; at >= start; at--) {
      const path = visited.get(at);
      if (path && path !== page.url.pathname && !formPage.test(path)) return history.go(at - now);
    }
    void goto(here.to);
  }

  // A restore with sync on finishes after the unlock, once iCloud's copy is in. Rust says so once.
  async function tellRestored() {
    const done = await sync.restored().catch(() => null);
    if (!done) return;
    const said = restoredText(done);
    if (!said.undo) return void toast.success(said.text, { duration: 15_000 });
    undos.add({ batch: done.batch, label: done.label });
    toast.success(said.text, { duration: 30_000, action: { label: "Undo", onClick: () => void undo(done.batch) } });
  }

  onMount(() => {
    void tellRestored();
    document.addEventListener("nura-sync", tellRestored);
    start = step();
    void prefs.load().catch(() => {});
    void memory.load();
    // The plan file download, if the user turned it on. Rust does nothing until a week has passed.
    void cmsDownload.check(false).then((done) => {
      const text = launchText(done);
      if (text) toast.info(text);
      if (done.imported.length > 0) changed.dispatchEvent(new Event("change"));
    }).catch(() => {});
    // Market news, if the user turned it on on this device. Rust checks only the feeds that are due, and summarizes new
    // items while the assistant is on. Then the narrator device words this week's digest, once.
    void news.check().catch(() => {}).finally(() => {
      void insights.narrate().then((done) => {
        if (done) changed.dispatchEvent(new Event("change"));
      }).catch(() => {});
    });
    void (async () => {
      if (page.url.pathname === "/" && !page.url.search) {
        const last = await call<string | null>("draft_load", { key: "view:last" }).catch(() => null);
        if (isPlace(last) && last !== "/") await goto(last, { replaceState: true }).catch(() => {});
      }
      ready = true;
    })();
    return () => {
      // The shell goes away only at a lock, which stops a running answer. The next unlock says so.
      if (panel.streaming) {
        panel.stopped = panel.streaming;
        panel.streaming = null;
      }
      document.removeEventListener("nura-sync", tellRestored);
      delete document.documentElement.dataset.section;
    };
  });
  // Dialogs and messages are drawn outside the shell and take the section's color too.
  $effect(() => void (document.documentElement.dataset.section = current));

  afterNavigate(async ({ type, from, to }) => {
    // The record on screen, for the palette. Its page adds the name and records the visit.
    if (to?.url) memory.arrive(to.url.pathname);
    if (to?.url) visited.set(step(), to.url.pathname);
    if (ready && to?.url) void call("draft_save", { key: "view:last", body: to.url.pathname + to.url.search }).catch(() => {});
    if (keepsPlace(type, from?.url?.pathname, to?.url?.pathname)) return;
    scroller.top();
    await tick();
    // Start reading and tabbing in the new page, not at the top of the menu.
    if (document.activeElement === document.body) document.querySelector("main")?.focus({ preventScroll: true });
  });

  let last = 0;
  function active() {
    const now = Date.now();
    if (now - last > 10_000) { last = now; void vault.ping(); }
  }

  const dialogOpen = () => !!document.querySelector("[role=dialog][data-state=open], [role=alertdialog][data-state=open]");
  const editing = (target: EventTarget | null) =>
    target instanceof HTMLElement && (target.isContentEditable || target.matches("textarea, input:not([type=checkbox], [type=radio], [type=button], [type=submit])"));
  const once = new Once();

  /** A shortcut or a menu command. A dialog that is open comes first, so nothing opens on top of it. */
  function run(command: Command) {
    if (!once.allow(command)) return;
    if (command === "lock") {
      // Only the iPad keyboard sends this. The Mac menu locks in Rust.
      void vault.lock();
    } else if (command === "close" && more) {
      shut();
    } else if (command === "close" && ios) {
      // iOS has one window, and closing it would leave nothing. ⌘W closes the sheet or dialog on top instead.
      if (quick || dialogOpen()) escape();
    } else if (command === "palette") {
      if (palette || !dialogOpen()) palette = !palette;
    } else if (command === "ask") {
      // ⌘J opens and closes Ask Nura. A dialog on top keeps it shut.
      if (panel.open || !dialogOpen()) panel.toggle();
    } else if (quick && command === "save") {
      // The sheet's button sits outside its form, and knows whether it may be saved now.
      const button = document.querySelector<HTMLButtonElement>("button[type=submit][form=quick-log]");
      if (button && !button.disabled) button.form?.requestSubmit(button);
    } else if (quick && command === "close") {
      // The sheet asks about its changes first, then any form under it.
      closeWindow();
    } else if (dialogOpen()) {
      return;
    } else if (command === "close") {
      closeWindow();
    } else if (command === "new") {
      const to = newPage(page.url.pathname);
      if (to) void goto(to);
      else palette = true;
    } else if (command === "log") {
      quick = logFor(page.url.pathname, memory.here);
    } else if (command === "settings") {
      void goto("/settings/security");
    } else if (command === "undo") {
      void undoLast();
    } else if (command === "find") {
      const field = document.querySelector<HTMLInputElement>("main input[type=search]");
      if (field) { field.focus(); field.select(); } else palette = true;
    } else save();
  }

  function save() {
    const own = document.activeElement?.closest("form");
    const forms = document.querySelectorAll<HTMLFormElement>("main form");
    const form = own ?? (forms.length === 1 ? forms[0] : null);
    // The button knows whether the form may be saved now.
    const button = form?.querySelector<HTMLButtonElement>("button[type=submit]");
    if (form && button && !button.disabled) form.requestSubmit(button);
  }

  /** Escape, sent to the focused dialog or sheet, which closes the way it does for the key itself. */
  function escape() {
    (document.activeElement ?? document.body).dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", code: "Escape", bubbles: true, cancelable: true }));
  }

  function keys(event: KeyboardEvent) {
    active();
    if (event.key === "Escape" && more && !event.defaultPrevented) {
      event.preventDefault();
      shut();
      return;
    }
    // Escape closes the panel when nothing on top of it takes the key first.
    if (event.key === "Escape" && panel.open && !event.defaultPrevented && !dialogOpen() && !palette && !quick) {
      event.preventDefault();
      panel.close();
      return;
    }
    const command = shortcut(event, editing(event.target));
    if (!command || event.defaultPrevented) return;
    event.preventDefault();
    if (!event.repeat) run(command);
  }

  onMount(() => {
    const menu = (event: Event) => {
      const command = (event as CustomEvent<Command>).detail;
      // Rust asks the page before the window closes. Saying it arrived lets a second close ask again instead of closing at once.
      if (command === "close") void call("window_close_heard").catch(() => {});
      run(command);
    };
    document.addEventListener("app-command", menu);
    return () => document.removeEventListener("app-command", menu);
  });

  // The menu in groups, with one pill that slides to the open section.
  type Place = (typeof places)[number][0];
  const groups: [string, Place[]][] = [
    ["Work", ["Today", "Tasks", "Activities", "Events", "Insights"]],
    ["Book", ["Customers", "Policies", "Plans"]],
    ["Files", ["Documents", "Reports"]],
    ["Vault", ["Settings"]],
  ];
  const hrefs = Object.fromEntries(places) as Record<Place, string>;
  // On a phone the menu is a tab bar: four sections, and More for the rest.
  const tabs: Place[] = ["Today", "Customers", "Tasks", "Activities"];
  const rest = places.map(([name]) => name).filter((name) => !tabs.includes(name));
  let more = $state(false);
  let moreButton = $state<HTMLButtonElement>();
  afterNavigate(() => (more = false));
  /** Closes the More sheet and gives focus back to its button. */
  function shut() {
    more = false;
    moreButton?.focus({ preventScroll: true });
  }
  let list = $state<HTMLElement>();
  let pill = $state<HTMLElement>();
  let moving = $state(false);
  $effect(() => {
    void current;
    const box = list;
    const mark = pill;
    if (!box || !mark) return;
    const place = () => {
      const link = box.querySelector<HTMLElement>('a[aria-current="page"]');
      mark.style.opacity = link ? "1" : "0";
      if (!link) return;
      mark.style.transform = `translate3d(${link.offsetLeft}px, ${link.offsetTop}px, 0)`;
      mark.style.width = `${link.offsetWidth}px`;
      mark.style.height = `${link.offsetHeight}px`;
    };
    // Lands in place first, then slides on later moves.
    void tick().then(() => {
      place();
      if (!moving) requestAnimationFrame(() => (moving = true));
    });
    const watcher = new ResizeObserver(place);
    watcher.observe(box);
    return () => watcher.disconnect();
  });
</script>

<svelte:head><title>{current ? `${current} - Nura` : "Nura"}</title></svelte:head>
<svelte:document onpointermove={active} onpointerdowncapture={active} onwheelcapture={active} onkeydown={keys} />

<svelte:window bind:innerWidth={width} />
<div class="shell" class:pushed={panel.open && mode === "push"} style:--panel-width="{panelWidth(panel.width, width)}px">
  <nav aria-label="Main">
    <div class="brand"><Nura size={40} /><span>Nura</span></div>
    <div class="list" bind:this={list}>
      <i class="pill" class:moving bind:this={pill} aria-hidden="true"></i>
      {#each groups as [label, names] (label)}
        <p class="label">{label}</p>
        {#each names as name (name)}
          {@const Icon = icons[name]}
          <a href={hrefs[name]} title={name} aria-current={current === name ? "page" : undefined}><Icon size={19} aria-hidden="true" /><span>{name}</span></a>
        {/each}
      {/each}
      <button type="button" title="Lock" onclick={() => vault.lock()}><Lock size={19} aria-hidden="true" /><span>Lock</span></button>
    </div>
  </nav>
  <div class="tabs" role="navigation" aria-label="Sections">
    {#each tabs as name (name)}
      {@const Icon = icons[name]}
      <a href={hrefs[name]} aria-current={current === name ? "page" : undefined}><Icon size={21} aria-hidden="true" /><span>{name === "Activities" ? "Activity" : name}</span></a>
    {/each}
    <button type="button" bind:this={moreButton} aria-expanded={more} aria-controls="more-sheet" class:on={rest.some((name) => name === current)} onclick={() => (more = !more)}><Ellipsis size={21} aria-hidden="true" /><span>More</span></button>
  </div>
  {#if more}
    <button type="button" class="scrim" aria-label="Close More" onclick={shut}></button>
    <div id="more-sheet" class="sheet" role="dialog" aria-label="More sections">
      {#each rest as name (name)}
        {@const Icon = icons[name]}
        <!-- Closes at once, so a form that asks about its changes isn't left under the sheet. -->
        <a href={hrefs[name]} aria-current={current === name ? "page" : undefined} onclick={() => (more = false)}><Icon size={22} aria-hidden="true" /><span>{name}</span></a>
      {/each}
      <button type="button" onclick={() => { more = false; panel.show(moreButton ?? null); }}><Sparkles size={22} aria-hidden="true" /><span>Ask Nura</span></button>
      <button type="button" onclick={() => vault.lock()}><Lock size={22} aria-hidden="true" /><span>Lock</span></button>
    </div>
  {/if}
  <div class="page" {@attach scroller.attach}>
    <div class="top">
      {#if deep}<button type="button" class="round back" aria-label="Back" onclick={back}><ChevronLeft size={22} aria-hidden="true" /></button>{/if}
      <button type="button" class="find" onclick={() => (palette = true)}><Search size={17} aria-hidden="true" /><span>Search people, plans and files</span><kbd>⌘K</kbd></button>
      <button type="button" class="ask" aria-label="Ask Nura" aria-expanded={panel.open} aria-keyshortcuts="Meta+J" title="Ask Nura (⌘J)" onclick={(event) => panel.toggle(event.currentTarget)}><Sparkles size={19} aria-hidden="true" /></button>
      <button type="button" class="round log" aria-label="Log activity" onclick={() => run("log")}><MessageCirclePlus size={20} aria-hidden="true" /></button>
      <Island />
    </div>
    <main tabindex="-1">{#if ready}{#if current === "Today"}<Notices />{/if}{@render children()}{/if}</main>
  </div>
</div>
{#if panel.open}<Panel {mode} />{/if}
<Palette bind:open={palette} />
{#if quick}<QuickLog to={quick} onclose={() => (quick = null)} />{/if}
<!-- Clear of the home indicator, and on a phone of the tab bar too. The Mac's insets are 0, so it keeps 24px.
     --toast-lift raises messages over a page's sticky action bar (set in app.css). -->
<Toaster position="bottom-center" offset={{ bottom: "calc(max(24px, calc(env(safe-area-inset-bottom) + 12px)) + var(--toast-lift, 0px))" }} mobileOffset={{ bottom: "calc(env(safe-area-inset-bottom) + 86px + var(--toast-lift, 0px))" }} />

<style>
  .shell { display: grid; grid-template-columns: 220px minmax(0, 1fr); height: 100dvh; background: radial-gradient(520px 380px at 92% 0, color-mix(in srgb, var(--section) 11%, transparent), transparent 70%), var(--background); }
  /* A floating glass island that hugs its menu, like the sidebar in Couchy and the Apple TV app. */
  nav { align-self: center; display: flex; flex-direction: column; max-height: calc(100dvh - max(12px, env(safe-area-inset-top)) - max(12px, env(safe-area-inset-bottom))); margin: max(12px, env(safe-area-inset-top)) 0 max(12px, env(safe-area-inset-bottom)) max(12px, env(safe-area-inset-left)); padding: 16px 12px 14px; border: 1px solid color-mix(in srgb, var(--foreground) 8%, transparent); border-radius: 28px; background: color-mix(in srgb, var(--card) 80%, transparent); backdrop-filter: blur(28px) saturate(1.3); -webkit-backdrop-filter: blur(28px) saturate(1.3); box-shadow: var(--shadow-float), inset 0 1px 0 rgb(255 255 255 / 0.07); overflow: auto; overscroll-behavior: contain; }
  .brand { display: flex; flex: none; align-items: center; gap: 10px; padding: 0 4px 6px; font-weight: 800; font-size: 17px; }
  .list { position: relative; display: flex; flex-direction: column; gap: 3px; }
  .label { margin: 14px 12px 4px; font-size: 0.68rem; font-weight: 700; letter-spacing: 0.08em; text-transform: uppercase; color: color-mix(in srgb, var(--muted-foreground) 85%, transparent); }
  .label:first-of-type { margin-top: 4px; }
  /* The one highlight. It slides between links instead of each link lighting up on its own. */
  .pill { position: absolute; top: 0; left: 0; z-index: 0; border-radius: 99px; background: var(--section); box-shadow: 0 10px 22px -12px color-mix(in srgb, var(--section) 80%, transparent); opacity: 0; pointer-events: none; }
  .pill.moving { transition: transform 0.3s cubic-bezier(0.22, 1, 0.36, 1), width 0.3s cubic-bezier(0.22, 1, 0.36, 1), height 0.3s cubic-bezier(0.22, 1, 0.36, 1), background-color 0.3s, border-radius 0.4s ease-out; }
  nav a, nav button { position: relative; z-index: 1; display: flex; align-items: center; gap: 12px; padding: 9px 14px; border-radius: 99px; color: var(--muted-foreground); font-weight: 600; transition: background 0.2s, color 0.2s, border-radius 0.4s ease-out, scale 0.5s var(--ease-blubber); }
  @media (hover: hover) { nav a:not([aria-current]):hover, nav button:hover { background: color-mix(in srgb, var(--section) 9%, transparent); color: var(--foreground); } }
  nav a[aria-current] { color: var(--primary-foreground); }
  @media (max-height: 760px) {
    nav { padding-block: 10px 8px; }
    .brand { padding-bottom: 2px; }
    .label { margin: 8px 12px 2px; }
    .label:first-of-type { margin-top: 2px; }
    nav a, nav button { padding-block: 6px; }
  }
  /* The same room on both sides of the content: from the sidebar on the left, and from the window edge on the right. Clear of the safe areas too. */
  /* --bar-inset is where a sticky bar sits above the bottom of a page. WebKit measures it from the inside of the
     page's bottom padding, which already keeps clear of the home indicator, and on a phone of the tab bar. */
  .page { --bar-inset: 12px; min-width: 0; overflow: auto; padding: max(14px, env(safe-area-inset-top)) max(88px, env(safe-area-inset-right)) max(40px, calc(env(safe-area-inset-bottom) + 24px)) 88px; scroll-padding: 20px; container: page / inline-size; }
  @media (max-width: 1100px) { .page { padding-left: 56px; padding-right: max(56px, env(safe-area-inset-right)); } }
  .top, main { width: 100%; max-width: 1480px; margin-inline: auto; }
  .top { position: relative; z-index: 4; display: flex; gap: 10px; align-items: center; }
  main:focus { outline: none; }
  .find { display: flex; align-items: center; gap: 10px; flex: 1; min-width: 0; min-height: 42px; padding: 9px 16px; border-radius: 99px; background: var(--card); color: var(--muted-foreground); }
  /* Ask Nura, beside the search pill. Its neighbours use other pebbles. */
  .ask { display: grid; flex: none; place-items: center; width: 42px; height: 42px; border-radius: var(--pebble-2); background: var(--card); color: var(--section); transition: border-radius 0.4s ease-out, scale 0.5s var(--ease-blubber); }
  .ask[aria-expanded="true"] { background: var(--section); color: var(--primary-foreground); }
  /* At 1280 px or wider the open panel pushes the page left instead of covering it. */
  .pushed .page { padding-right: calc(var(--panel-width, 380px) + 36px); }
  .find span { flex: 1; min-width: 0; overflow: hidden; text-align: left; text-overflow: ellipsis; white-space: nowrap; }
  main { display: grid; grid-template-columns: minmax(0, 1fr); gap: 14px; padding-top: 18px; }
  @media (max-width: 1100px) {
    .shell { grid-template-columns: 78px minmax(0, 1fr); }
    nav { align-items: center; padding: 14px 8px; border-radius: 39px; }
    .list { align-items: center; }
    /* The rail keeps the groups as short rules instead of words. */
    .label, .label:first-of-type { width: 22px; height: 2px; margin: 8px auto; border-radius: 2px; font-size: 0; background: color-mix(in srgb, var(--muted-foreground) 30%, transparent); }
    .pill { border-radius: var(--pebble-2); }
    .brand { justify-content: center; padding: 0 0 12px; }
    .brand :global(svg) { width: 34px; height: 34px; }
    nav a, nav button { justify-content: center; width: 44px; height: 44px; padding: 0; border-radius: var(--pebble-1); }
    nav a:nth-of-type(3n + 2) { border-radius: var(--pebble-3); }
    nav a:nth-of-type(3n) { border-radius: var(--pebble-4); }
    nav a[aria-current] { border-radius: var(--pebble-2); }
    @media (hover: hover) { nav a:hover { border-radius: var(--pebble-2); } }
    nav span { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
  }
  /* Touch: links a finger can hit. The rail has no hover titles to name its icons, so it shows short names under them. */
  @media (pointer: coarse) {
    nav a, nav button, .find { min-height: 44px; }
    .ask { width: 44px; height: 44px; }
  }
  @media (pointer: coarse) and (max-width: 1100px) {
    nav { padding-inline: 6px; }
    nav a, nav button { flex-direction: column; gap: 3px; width: 64px; height: auto; min-height: 52px; padding: 7px 0 6px; }
    :is(nav a, nav button) span { position: static; width: auto; height: auto; overflow: visible; clip-path: none; font-size: 10px; font-weight: 700; line-height: 1; }
  }
  /* Phones: the side menu gives way to a tab bar along the bottom, clear of the home indicator. */
  .tabs, .sheet, .scrim, .round { display: none; }
  @media (max-width: 700px) {
    .shell { grid-template-columns: minmax(0, 1fr); height: 100dvh; }
    nav { display: none; }
    .page { --bar-inset: -14px; padding: calc(env(safe-area-inset-top) + 8px) 12px calc(env(safe-area-inset-bottom) + 96px); }
    /* Above the Today scene's words, which share its layer, so the vault panel isn't drawn under them. */
    .top { z-index: 6; gap: 8px; }
    .find kbd { display: none; }
    /* Back and quick log sit beside the search box as small pebbles. */
    .round { display: grid; flex: none; place-items: center; width: 44px; height: 44px; background: var(--card); color: var(--foreground); box-shadow: var(--shadow-rest); transition: border-radius 0.4s ease-out, scale 0.5s var(--ease-blubber); }
    .back { border-radius: var(--pebble-1); }
    .log { border-radius: var(--pebble-3); color: var(--section); }
    main { gap: 12px; padding-top: 12px; }
    /* A frosted strip under the status bar, so scrolled content doesn't run behind the clock. */
    .shell::before { content: ""; position: fixed; z-index: 21; inset: 0 0 auto; height: env(safe-area-inset-top); background: color-mix(in srgb, var(--background) 72%, transparent); backdrop-filter: blur(18px) saturate(1.3); -webkit-backdrop-filter: blur(18px) saturate(1.3); pointer-events: none; }
    .tabs { position: fixed; z-index: 20; left: 10px; right: 10px; bottom: calc(env(safe-area-inset-bottom) + 6px); display: grid; grid-template-columns: repeat(5, minmax(0, 1fr)); gap: 2px; padding: 6px; border: 1px solid color-mix(in srgb, var(--foreground) 8%, transparent); border-radius: 30px; background: color-mix(in srgb, var(--card) 82%, transparent); backdrop-filter: blur(28px) saturate(1.3); -webkit-backdrop-filter: blur(28px) saturate(1.3); box-shadow: var(--shadow-float), inset 0 1px 0 rgb(255 255 255 / 0.07); }
    .tabs a, .tabs button { display: grid; justify-items: center; gap: 2px; padding: 7px 0 6px; border-radius: 22px; color: var(--muted-foreground); font-size: 11px; font-weight: 700; transition: background-color 0.2s, color 0.2s, scale 0.5s var(--ease-blubber); }
    .tabs [aria-current], .tabs .on { background: var(--section); color: var(--primary-foreground); box-shadow: 0 8px 18px -10px color-mix(in srgb, var(--section) 80%, transparent); }
    /* The on-screen keyboard covers the bottom of the screen, so the tab bar steps aside while it is up. */
    :global(:root[data-soft-keys]) .tabs { display: none; }
    .scrim { position: fixed; inset: 0; z-index: 18; display: block; background: color-mix(in srgb, #1a1430 28%, transparent); }
    .sheet { position: fixed; z-index: 19; left: 10px; right: 10px; bottom: calc(env(safe-area-inset-bottom) + 86px); display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; padding: 12px; border-radius: 28px; background: var(--popover); box-shadow: var(--shadow-float); animation: rise 0.3s cubic-bezier(0.22, 1, 0.36, 1); }
    .sheet a, .sheet button { display: grid; justify-items: center; gap: 6px; padding: 14px 4px; border-radius: 22px; background: var(--background); color: var(--foreground); font-size: 13px; font-weight: 700; }
    .sheet a:nth-child(3n + 1), .sheet button { border-radius: 24px 20px 26px 22px; }
    .sheet [aria-current] { background: var(--section-soft); }
  }
  @keyframes rise { from { opacity: 0; translate: 0 12px; } }
  @media (prefers-reduced-motion: reduce) { nav a, nav button, .pill.moving, .round, .ask { transition: none; } .sheet { animation: none; } }
</style>
