<script lang="ts">
  import { afterNavigate, goto } from "$app/navigation";
  import { page } from "$app/state";
  import { onMount, tick, type Snippet } from "svelte";
  import { BarChart3, CalendarDays, Check, FileText, House, Lock, MessageCircle, Package, Search, Settings, ShieldCheck, Users } from "@lucide/svelte";
  import { toast } from "svelte-sonner";
  import { Toaster } from "$lib/components/ui/sonner";
  import { cmsDownload } from "$lib/plans/api";
  import { launchText } from "$lib/plans/download";
  import Nura from "$lib/nura/Nura.svelte";
  import { vault } from "$lib/vault/api";
  import Notices from "$lib/settings/Notices.svelte";
  import { prefs } from "$lib/settings/prefs.svelte";
  import { call, changed, undoLast } from "./call";
  import Island from "./Island.svelte";
  import Palette from "./Palette.svelte";
  import { places, sectionOf } from "./places";
  import { scroller } from "./scroll";
  import { isPlace, keepsPlace, newPage, Once, shortcut, type Command } from "./shortcuts";

  let { children }: { children: Snippet } = $props();
  let palette = $state(false);
  // The page shows once the last view is known, so Today doesn't flash first.
  let ready = $state(false);

  const icons = { Today: House, Customers: Users, Policies: ShieldCheck, Plans: Package, Activities: MessageCircle, Tasks: Check, Events: CalendarDays, Documents: FileText, Reports: BarChart3, Settings };
  const here = $derived(sectionOf(page.url.pathname));
  const current = $derived(here.known ? here.name : "");

  onMount(() => {
    void prefs.load().catch(() => {});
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
    } else if (dialogOpen()) {
      return;
    } else if (command === "close") {
      if (document.dispatchEvent(new CustomEvent("app-close", { cancelable: true }))) void call("window_close");
    } else if (command === "new") {
      const to = newPage(page.url.pathname);
      if (to) void goto(to);
      else palette = true;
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
    const menu = (event: Event) => run((event as CustomEvent<Command>).detail);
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
      <a href={to} aria-current={current === name ? "page" : undefined} class:bottom={name === "Settings"}><Icon size={19} aria-hidden="true" /><span>{name}</span></a>
    {/each}
    <button type="button" onclick={() => vault.lock()}><Lock size={19} aria-hidden="true" /><span>Lock</span></button>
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
<Toaster position="bottom-center" />

<style>
  .shell { display: grid; grid-template-columns: 220px minmax(0, 1fr); height: 100vh; background: radial-gradient(520px 380px at 92% 0, color-mix(in srgb, var(--section) 11%, transparent), transparent 70%), var(--background); }
  nav { display: flex; flex-direction: column; gap: 3px; margin: 12px 0 12px 12px; padding: 14px 12px; border-radius: 28px; background: var(--card); overflow: auto; }
  .brand { display: flex; align-items: center; gap: 10px; padding: 0 4px 12px; font-weight: 800; font-size: 17px; }
  nav a, nav button { position: relative; display: flex; align-items: center; gap: 12px; padding: 9px 14px; border-radius: 99px; color: var(--muted-foreground); font-weight: 600; transition: background 0.2s, transform 0.25s cubic-bezier(0.3, 1.6, 0.5, 1); }
  nav a:hover, nav button:hover { transform: translateX(4px); }
  nav a[aria-current] { background: var(--section); color: var(--primary-foreground); }
  /* The active pill gives like a beluga's melon: hover presses it flat and wide, it wobbles, and it jiggles back taller on release.
     linear() is a damped spring; webviews without it fall back to the overshooting cubic-bezier. */
  nav a[aria-current] { transition: background 0.2s, scale 0.6s cubic-bezier(0.3, 1.8, 0.5, 1); transition: background 0.2s, scale 0.9s linear(0, 0.199, 0.458, 0.725, 0.961, 1.141, 1.255, 1.304, 1.298, 1.252, 1.183, 1.106, 1.035, 0.977, 0.937, 0.917, 0.913, 0.922, 0.94, 0.961, 0.983, 1.001, 1.014, 1.022, 1.025, 1.023, 1.019, 1.013, 1.007, 1.002, 0.997, 0.994, 0.993, 0.993, 0.994, 0.996, 0.997, 0.999, 1, 1.001, 1); }
  nav a[aria-current]:hover { transform: none; scale: 1.06 0.9; }
  nav a[aria-current]:active { scale: 1.09 0.84; }
  .bottom { margin-top: auto; }
  .page { min-width: 0; overflow: auto; padding: 14px 22px 40px; scroll-padding: 20px; }
  .top { position: relative; z-index: 4; display: flex; gap: 10px; align-items: center; }
  main:focus { outline: none; }
  .find { display: flex; align-items: center; gap: 10px; flex: 1; min-width: 0; min-height: 42px; padding: 9px 16px; border-radius: 99px; background: var(--card); color: var(--muted-foreground); }
  .find span { flex: 1; min-width: 0; overflow: hidden; text-align: left; text-overflow: ellipsis; white-space: nowrap; }
  main { display: grid; grid-template-columns: minmax(0, 1fr); gap: 14px; padding-top: 18px; }
  @media (max-width: 900px) {
    .shell { grid-template-columns: 78px minmax(0, 1fr); }
    nav { align-items: center; padding: 14px 8px; border-radius: 99px; }
    nav span { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); }
  }
  @media (prefers-reduced-motion: reduce) { nav a, nav button { transition: none; } nav a:hover, nav button:hover { transform: none; } nav a[aria-current]:hover, nav a[aria-current]:active { scale: none; } }
</style>
