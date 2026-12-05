// The recovery record's strength meter (ticket 19) matches the rule Rust enforces.
import { expect, test } from "bun:test";
import { strength } from "../src/lib/settings/strength";

test("the meter gives what src-tauri/src/sync/recovery.rs gives", () => {
  expect(strength("abcdefghijklmn").label).toBe("weak");
  expect(strength("abcdefghijklmnopq").label).toBe("weak");
  expect(strength("orchard teacup sunday").label).toBe("good");
  expect(strength("orchard teacup sunday marble lantern").bits).toBeGreaterThanOrEqual(75);
  expect(strength("Tr4!x#9qLm@2Zp&7Vw").label).toBe("fair");
  expect(strength("Tr4!x#9qLm@2Zp&7Vw-Kd8%nQ3^").label).toBe("strong");
  expect(strength("").bits).toBe(0);
});
