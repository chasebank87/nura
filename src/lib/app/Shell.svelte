<script lang="ts">
  import { afterNavigate, goto } from "$app/navigation";
  import { page } from "$app/state";
  import { onMount, tick, type Snippet } from "svelte";
  import { BarChart3, CalendarDays, Check, FileText, House, Lock, MessageCircle, Package, Search, Settings, ShieldCheck, Users } from "@lucide/svelte";
  import { toast } from "svelte-sonner";
  import { Toaster } from "$lib/components/ui/sonner";
  import { cmsDownload } from "$lib/plans/api";
  import { launchText } from "$lib/plans/download";
  import QuickLog from "$lib/activities/QuickLog.svelte";
  import Nura from "$lib/nura/Nura.svelte";
  import { vault } from "$lib/vault/api";
  import Notices from "$lib/settings/Notices.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  import { call, changed, undoLast } from "./call";
  import { closeWindow } from "./form.svelte";
  import Island from "./Island.svelte";
  import Palette from "./Palette.svelte";
  import { places, sectionOf } from "./places";
  import { memory } from "./recents.svelte";
  import { scroller } from "./scroll";
  import { isPlace, keepsPlace, logFor, newPage, Once, shortcut, type Command, type LogFor } from "./shortcuts";

  let { children }: { children: Snippet } = $props();
  let palette = $state(false);
  // The quick log sheet and the links it starts with, while it shows.
  let quick = $state<LogFor | null>(null);
  // The page shows once the last view is known, so Today doesn't flash first.
  let ready = $state(false);

  const icons = { Today: House, Customers: Users, Policies: ShieldCheck, Plans: Package, Activities: MessageCircle, Tasks: Check, Events: CalendarDays, Documents: FileText, Reports: BarChart3, Settings };
  const here = $derived(sectionOf(page.url.pathname));
  const current = $derived(here.known ? here.name : "");

  onMount(() => {
    void prefs.load().catch(() => {});
    void memory.load();
    // The plan file download, if the user turned it on. Rust does nothing until a week has passed.
    void cmsDownload.check(false).then((done) => {
      const text = launchText(done);
      if (text) toast.info(text);
      if (done.imported.length > 0) changed.dispatchEvent(new Event("change"));
    }).catch(() => {});
    void (async () => {
      if (page.url.pathname === "/" && !page.url.search) {
        const last = await call<string | null>("draft_load", { key: "view:last" }).catch(() => null);
        if (isPlace(last) && last !== "/") await goto(last, { replaceState: true }).catch(() => {});
      }
      ready = true;
    })();
    return () => delete document.documentElement.dataset.section;
  });
  // Dialogs and messages are drawn outside the shell and take the section's color too.
  $effect(() => void (document.documentElement.dataset.section = current));

  afterNavigate(async ({ type, from, to }) => {
    // The record on screen, for the palette. Its page adds the name and records the visit.
    if (to?.url) memory.arrive(to.url.pathname);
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
    if (command === "palette") {
      if (palette || !dialogOpen()) palette = !palette;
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

  function keys(event: KeyboardEvent) {
    active();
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
</script>

<svelte:head><title>{current ? `${current} - Nura` : "Nura"}</title></svelte:head>
<svelte:document onpointermove={active} onpointerdowncapture={active} onwheelcapture={active} onkeydown={keys} />

<div class="shell">
  <nav aria-label="Main">
    <div class="brand"><Nura size={40} /><span>Nura</span></div>
    {#each places as [name, to] (name)}
      {@const Icon = icons[name]}
      <a href={to} title={name} aria-current={current === name ? "page" : undefined} class:bottom={name === "Settings"}><Icon size={19} aria-hidden="true" /><span>{name}</span></a>
    {/each}
    <button type="button" title="Lock" onclick={() => vault.lock()}><Lock size={19} aria-hidden="true" /><span>Lock</span></button>
  </nav>
  <div class="page" {@attach scroller.attach}>
    <div class="top">
      <button type="button" class="find" onclick={() => (palette = true)}><Search size={17} aria-hidden="true" /><span>Search people, plans and files</span><kbd>⌘K</kbd></button>
      <Island />
    </div>
    <main tabindex="-1">{#if ready}{#if current === "Today"}<Notices />{/if}{@render children()}{/if}</main>
  </div>
</div>
<Palette bind:open={palette} />
{#if quick}<QuickLog to={quick} onclose={() => (quick = null)} />{/if}
<Toaster position="bottom-center" />

<style>
  .shell { display: grid; grid-template-columns: 220px minmax(0, 1fr); height: 100vh; background: radial-gradient(520px 380px at 92% 0, color-mix(in srgb, var(--section) 11%, transparent), transparent 70%), var(--background); }
  nav { display: flex; flex-direction: column; gap: 3px; margin: 12px 0 12px 12px; padding: 14px 12px; border-radius: 28px; background: var(--card); box-shadow: var(--shadow-rest); overflow: auto; }
  .brand { display: flex; align-items: center; gap: 10px; padding: 0 4px 12px; font-weight: 800; font-size: 17px; }
  nav a, nav button { position: relative; display: flex; align-items: center; gap: 12px; padding: 9px 14px; border-radius: 99px; color: var(--muted-foreground); font-weight: 600; transition: background 0.2s, color 0.2s, border-radius 0.4s ease-out, scale 0.5s var(--ease-blubber); }
  nav a:not([aria-current]):hover, nav button:hover { background: color-mix(in srgb, var(--section) 9%, var(--card)); color: var(--foreground); }
  nav a[aria-current] { background: var(--section); color: var(--primary-foreground); }
  .bottom { margin-top: auto; }
  .page { min-width: 0; overflow: auto; padding: 14px 22px 40px; scroll-padding: 20px; container: page / inline-size; }
  .top, main { width: 100%; max-width: 1480px; margin-inline: auto; }
  .top { position: relative; z-index: 4; display: flex; gap: 10px; align-items: center; }
  main:focus { outline: none; }
  .find { display: flex; align-items: center; gap: 10px; flex: 1; min-width: 0; min-height: 42px; padding: 9px 16px; border-radius: 99px; background: var(--card); color: var(--muted-foreground); }
  .find span { flex: 1; min-width: 0; overflow: hidden; text-align: left; text-overflow: ellipsis; white-space: nowrap; }
  main { display: grid; grid-template-columns: minmax(0, 1fr); gap: 14px; padding-top: 18px; }
  @media (max-width: 1100px) {
    .shell { grid-template-columns: 78px minmax(0, 1fr); }
    nav { align-items: center; padding: 14px 8px; border-radius: 39px; }
    .brand { justify-content: center; padding: 0 0 12px; }
    .brand :global(svg) { width: 34px; height: 34px; }
    nav a, nav button { justify-content: center; width: 44px; height: 44px; padding: 0; border-radius: var(--pebble-1); }
    nav a:nth-of-type(3n + 2) { border-radius: var(--pebble-3); }
    nav a:nth-of-type(3n) { border-radius: var(--pebble-4); }
    nav a:hover, nav a[aria-current] { border-radius: var(--pebble-2); }
    nav span { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
  }
  @media (prefers-reduced-motion: reduce) { nav a, nav button { transition: none; } }
</style>
