// Touch screens: the iPhone and iPad builds. The Mac has a fine pointer, so none of the touch parts run there.

/** True in the iOS app. An iPad webview calls itself a Mac, so its touch points tell it apart. */
export const ios =
  typeof navigator !== "undefined" &&
  (/iPhone|iPad|iPod/.test(navigator.userAgent) || (/Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1));

/** What sinks when pressed. Matches the press rule in app.css. */
const PRESSABLE = 'button, [role="button"], [role="tab"], [data-slot="button"], nav a, [role="navigation"] a, summary';
/** A tap is quick, so the press shows for at least this long. */
const SHORTEST = 90;

/** Keys a software keyboard doesn't have. One of these means a hardware keyboard is attached. */
const hardware = (event: KeyboardEvent) =>
  event.metaKey || event.ctrlKey || event.key === "Tab" || event.key === "Escape" || !!event.key?.startsWith("Arrow");

/**
 * Starts the touch layer and returns its cleanup:
 * - `data-keyboard` on the root once a hardware keyboard is used, so the ⌘ hints show again.
 * - `data-press` on the control under a finger. It replaces `:active`, which iOS holds through the start of a scroll.
 * - `--vv-top` and `--vv-height`, the part of the page the on-screen keyboard leaves visible, for dialogs to sit in.
 * - `data-soft-keys` on the root while the on-screen keyboard is up, so the phone's tab bar can step aside.
 */
export function watchTouch(): () => void {
  const stops: (() => void)[] = [];
  function on<E extends Event>(target: EventTarget, name: string, run: (event: E) => void, options: AddEventListenerOptions = {}) {
    const listener = run as EventListener;
    target.addEventListener(name, listener, options);
    stops.push(() => target.removeEventListener(name, listener, options));
  }
  const root = document.documentElement;
  on<KeyboardEvent>(document, "keydown", (event) => { if (hardware(event)) root.dataset.keyboard = ""; }, { capture: true });
  if (!matchMedia("(pointer: coarse)").matches) return () => stops.forEach((stop) => stop());

  let pressed: Element | null = null;
  let since = 0;
  let timer = 0;
  const release = (now = false) => {
    clearTimeout(timer);
    const button = pressed;
    if (!button) return;
    const left = now ? 0 : SHORTEST - (performance.now() - since);
    const lift = () => { button.removeAttribute("data-press"); if (pressed === button) pressed = null; };
    if (left > 0) timer = window.setTimeout(lift, left);
    else lift();
  };
  on<PointerEvent>(document, "pointerdown", (event) => {
    if (event.pointerType === "mouse") return;
    release(true);
    const target = event.target instanceof Element ? event.target.closest(PRESSABLE) : null;
    if (!target || target.matches(":disabled, [aria-disabled='true']")) return;
    pressed = target;
    since = performance.now();
    target.setAttribute("data-press", "");
  }, { capture: true, passive: true });
  on(document, "pointerup", () => release(), { capture: true, passive: true });
  // iOS cancels the pointer when a drag turns into a scroll. A scroll that starts some other way lifts the press too.
  on(document, "pointercancel", () => release(true), { capture: true, passive: true });
  on(document, "scroll", () => release(true), { capture: true, passive: true });

  const view = window.visualViewport;
  let reveal = 0;
  if (view) {
    const fit = () => {
      root.style.setProperty("--vv-top", `${view.offsetTop}px`);
      root.style.setProperty("--vv-height", `${view.height}px`);
      // The layout viewport keeps its height when the keyboard opens, and the visible part loses a third or more. Times the scale, so a pinch zoom doesn't count.
      root.toggleAttribute("data-soft-keys", view.height * view.scale < root.clientHeight * 0.75);
      // A sheet shrinks to fit above the keyboard, and iOS doesn't scroll the field it focused back into the sheet's view.
      // Again once the keyboard has finished rising, since iOS runs its own focus scroll during the animation.
      const field = document.activeElement;
      if (field instanceof HTMLElement && field.matches("input, textarea, select, [contenteditable]") && field.closest('[data-slot="dialog-content"]')) {
        clearTimeout(reveal);
        const show = () => field.scrollIntoView({ block: "nearest" });
        requestAnimationFrame(show);
        reveal = window.setTimeout(show, 350);
      }
    };
    on(view, "resize", fit);
    on(view, "scroll", fit);
    fit();
  }
  return () => {
    release(true);
    clearTimeout(reveal);
    stops.forEach((stop) => stop());
    root.removeAttribute("data-soft-keys");
  };
}
