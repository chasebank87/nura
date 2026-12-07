// Settings › Other AI apps: the snippet and the paired-app lines. Every value is invented.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { aboutApps, clientText, snippet } from "../src/lib/ai/mcp";

test("the snippet starts the helper by its absolute path", () => {
  const helper = "/Applications/Nura.app/Contents/MacOS/nura-mcp";
  expect(JSON.parse(snippet(helper))).toEqual({ mcpServers: { nura: { command: helper } } });
  expect(snippet(helper)).toContain('\n  "mcpServers"');
});

test("a paired app says whether it is allowed", () => {
  expect(clientText({ signer: "T:x", name: "Example", allowed: false, last_used: 1_800_000_000 })).toBe("Denied");
  expect(clientText({ signer: "T:x", name: "Example", allowed: true, last_used: null })).toBe("Allowed");
  expect(clientText({ signer: "T:x", name: "Example", allowed: true, last_used: 1_800_000_000 })).toStartWith("Allowed, last used ");
});

test("Settings shows the relay instead of the placeholder", () => {
  const page = readFileSync(join(import.meta.dir, "..", "src/routes/settings/nura/+page.svelte"), "utf8");
  expect(page).toContain("<OtherApps />");
  expect(page).not.toContain("Not available yet.");
});

test("the copy names the device it runs on", () => {
  expect(aboutApps("this Mac")).toStartWith("Claude Desktop, Claude Code and other apps on this Mac can read");
});
