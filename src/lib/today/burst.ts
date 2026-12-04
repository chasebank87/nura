import { prefs } from "$lib/settings/prefs.svelte";

const colors = ["#f4b8e4", "#a6d189", "#8caaee", "#e5c890", "#81c8be", "#ca9ee6", "#ef9f76"];

/** A short spray of confetti from an element. It never blocks input. Settings and Reduce Motion turn it off. */
export function burst(from: Element | undefined | null, count: number) {
  if (!from || !prefs.celebrations || !prefs.motion || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  const box = from.getBoundingClientRect();
  const big = count > 20;
  for (let i = 0; i < count; i++) {
    const piece = document.createElement("i");
    const size = 5 + Math.random() * 9;
    piece.setAttribute("aria-hidden", "true");
    piece.style.cssText = `position:fixed;pointer-events:none;z-index:60;border-radius:40%;width:${size}px;height:${size * (0.6 + Math.random())}px;background:${colors[i % colors.length]};left:${box.x + box.width / 2}px;top:${box.y + box.height / 2}px`;
    document.body.append(piece);
    const turn = Math.random() * Math.PI * 2;
    const far = 40 + Math.random() * (big ? 210 : 60);
    const [x, y] = [Math.cos(turn) * far, Math.sin(turn) * far];
    piece.animate(
      [
        { transform: "none", opacity: 1 },
        { transform: `translate(${x}px, ${y - 20}px) rotate(${turn * 200}deg)`, opacity: 1, offset: 0.6 },
        { transform: `translate(${x * 1.1}px, ${y + 70}px) rotate(${turn * 300}deg)`, opacity: 0 },
      ],
      { duration: big ? 1100 : 480, easing: "cubic-bezier(.1,.8,.4,1)" },
    ).onfinish = () => piece.remove();
  }
}
