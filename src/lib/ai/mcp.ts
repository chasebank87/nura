// Settings › Other AI apps (spec §9.2): the switch, the paired apps and the config snippet. Rust decides every call;
// this file only words the page. No Svelte, so the tests can check every line.

/** One app the user answered for, keyed on its code signature. */
export type McpClient = { signer: string; name: string; allowed: boolean; last_used: number | null };

/** What `ai_mcp_status` returns. `helper` is the absolute path of `nura-mcp` beside the app. */
export type McpStatus = { available: boolean; on: boolean; clients: McpClient[]; helper: string };

/** The `claude_desktop_config.json` entry that starts the helper. */
export function snippet(helper: string): string {
  return JSON.stringify({ mcpServers: { nura: { command: helper } } }, null, 2);
}

/** "Allowed, last used 7 Dec 2026" or "Denied". */
export function clientText(c: McpClient): string {
  if (!c.allowed) return "Denied";
  if (c.last_used === null) return "Allowed";
  const day = new Date(c.last_used * 1000).toLocaleDateString(undefined, { dateStyle: "medium" });
  return `Allowed, last used ${day}`;
}

/** `here` is "this Mac" from `$lib/app/device`. */
export const aboutApps = (here: string) =>
  `Claude Desktop, Claude Code and other apps on ${here} can read your book's totals, with groups under 11 hidden, and public plan data. Each app asks you first.`;
export const KEEPS =
  "These apps send what they read to their own AI provider, which may keep it. Comparing many answers could narrow a small group down.";
export const OPEN_NEEDED = "Nura must be open and unlocked for them to work.";
export const NO_APPS = "No app has asked yet.";
export const notHere = (here: string) => `Other AI apps can't use Nura's tools on ${here}.`;
