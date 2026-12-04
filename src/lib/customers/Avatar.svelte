<script lang="ts" module>
  const colors = ["#f4b8e4", "#a6d189", "#8caaee", "#e5c890", "#81c8be", "#ca9ee6", "#ef9f76"];
  export const colorOf = (name: string) => colors[[...name].reduce((n, c) => n + c.charCodeAt(0), 0) % colors.length];
</script>

<script lang="ts">
  let { name, size = 48 }: { name: string; size?: number } = $props();
  const initials = $derived(name.split(/\s+/).filter(Boolean).map((p) => p[0]).slice(0, 2).join("").toUpperCase());
  const color = $derived(colorOf(name));
</script>

<span class="avatar" aria-hidden="true" style:background={color} style:width="{size}px" style:height="{size}px" style:font-size="{size * 0.36}px">{initials}</span>

<style>
  .avatar { display: grid; place-items: center; flex: none; color: #232634; font-weight: 800; border-radius: 38% 62% 55% 45% / 58% 42% 58% 42%; }
</style>
