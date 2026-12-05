// The Mac and iOS apps are linked: version x.y.z-beta.N, build number N on both, and iOS's
// CFBundleShortVersionString x.y.z. scripts/bump-version.sh <N> sets all of it together.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { versionWords } from "../src/lib/app/version";

const root = join(import.meta.dir, "..");
const read = (file: string) => readFileSync(join(root, file), "utf8");
const conf = JSON.parse(read("src-tauri/tauri.conf.json"));
const version: string = conf.version;
const linked = /^(\d+\.\d+\.\d+)-beta\.([1-9]\d*)$/.exec(version);
const plistShort = (file: string) => /<key>CFBundleShortVersionString<\/key>\s*<string>([^<]+)<\/string>/.exec(read(file))?.[1];

test("the version is x.y.z-beta.N", () => {
  expect(linked).not.toBeNull();
});

test("both build numbers are the beta number", () => {
  const beta = linked?.[2];
  expect(conf.bundle.macOS.bundleVersion).toBe(beta);
  expect(conf.bundle.iOS.bundleVersion).toBe(beta);
  expect(conf.bundle.iOS.bundleVersion).toBe(conf.bundle.macOS.bundleVersion);
});

test("the iOS project carries the same build number", () => {
  const beta = linked?.[2];
  expect(/^ *CFBundleVersion: "(\d+)"$/m.exec(read("src-tauri/gen/apple/project.yml"))?.[1]).toBe(beta);
  expect(/<key>CFBundleVersion<\/key>\s*<string>([^<]+)<\/string>/.exec(read("src-tauri/gen/apple/nura_iOS/Info.plist"))?.[1]).toBe(beta);
});

test("CFBundleShortVersionString is x.y.z on iOS and macOS", () => {
  const short = linked?.[1];
  expect(/^ *CFBundleShortVersionString: (\S+)$/m.exec(read("src-tauri/gen/apple/project.yml"))?.[1]).toBe(short);
  expect(plistShort("src-tauri/gen/apple/nura_iOS/Info.plist")).toBe(short);
  expect(plistShort("src-tauri/Info.plist")).toBe(short);
});

test("package.json, Cargo.toml and Cargo.lock have the same version", () => {
  expect(JSON.parse(read("package.json")).version).toBe(version);
  expect(/^\[package\]\nname = "nura"\nversion = "([^"]+)"$/m.exec(read("src-tauri/Cargo.toml"))?.[1]).toBe(version);
  expect(/^name = "nura"\nversion = "([^"]+)"$/m.exec(read("src-tauri/Cargo.lock"))?.[1]).toBe(version);
});

test("Settings shows the version as words", () => {
  expect(versionWords("0.1.0-beta.6")).toBe("0.1.0 beta 6");
  expect(versionWords("1.2.0")).toBe("1.2.0");
  expect(read("src/routes/settings/+page.svelte")).toContain("shownVersion");
});

test("the iOS release takes its build number from tauri.conf.json", () => {
  const script = read("scripts/ios-release.sh");
  expect(script).toContain("bundle.iOS.bundleVersion");
  expect(script).not.toContain("--build-number");
});
