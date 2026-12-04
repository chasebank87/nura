// The page area scrolls on its own, so SvelteKit's window scrolling doesn't apply to it.
let node: HTMLElement | null = null;
let stop = () => {};

/** Data arrives after the page does, so this keeps trying until the page is tall enough. */
function restore(top: number) {
  stop();
  if (!node) return;
  const at = node;
  const until = Date.now() + 3000;
  let frame = 0;
  const end = () => {
    cancelAnimationFrame(frame);
    for (const name of ["wheel", "pointerdown", "keydown"]) at.removeEventListener(name, end);
    stop = () => {};
  };
  const step = () => {
    at.scrollTop = top;
    if (Math.abs(at.scrollTop - top) < 2 || Date.now() > until) end();
    else frame = requestAnimationFrame(step);
  };
  // The user's own scrolling wins.
  for (const name of ["wheel", "pointerdown", "keydown"]) at.addEventListener(name, end, { passive: true });
  stop = end;
  step();
}

export const scroller = {
  attach(element: HTMLElement) {
    node = element;
    return () => { if (node === element) node = null; };
  },
  top() {
    stop();
    if (node) node.scrollTop = 0;
  },
  capture: () => node?.scrollTop ?? 0,
  restore,
};
