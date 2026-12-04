// The recent and pinned records in the palette, and the commands for the record on screen.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { actionsFor, addVisit, ago, cap, catchUp, hitRecord, hrefOf, isPinned, pin, recordAt, removeRecord, rename, toVisits, type Visit } from "../src/lib/app/recents";

const visit = (id: string, at = 0, name = `Name ${id}`): Visit => ({ kind: "customer", id, name, at });
const ids = (list: Visit[]) => list.map((v) => v.id);

test("a visit goes first, once, and the list keeps 20", () => {
  let list: Visit[] = [];
  for (let i = 0; i < 25; i++) list = addVisit(list, visit(String(i), i * 120_000));
  expect(list.length).toBe(cap);
  expect(list[0].id).toBe("24");
  expect(list.at(-1)!.id).toBe("5");
  list = addVisit(list, visit("10", 10_000_000));
  expect(ids(list).filter((id) => id === "10").length).toBe(1);
  expect(list[0]).toEqual(visit("10", 10_000_000));
  expect(list.length).toBe(cap);
});

test("the same record of another kind is a different record", () => {
  const list = addVisit([visit("a")], { kind: "policy", id: "a", name: "Plan", at: 120_000 });
  expect(list.length).toBe(2);
});

test("a page that reloads while open doesn't write again", () => {
  const list = [visit("a", 1000)];
  expect(addVisit(list, visit("a", 30_000))).toBe(list);
  expect(addVisit(list, visit("a", 30_000, "New name"))).not.toBe(list);
  expect(addVisit(list, visit("a", 70_000))[0].at).toBe(70_000);
});

test("pins keep their order, skip doubles and stop at 20", () => {
  let pins: Visit[] = [];
  pins = pin(pins, visit("a"));
  pins = pin(pins, visit("b"));
  expect(pin(pins, visit("a"))).toBe(pins);
  expect(ids(pins)).toEqual(["a", "b"]);
  expect(isPinned(pins, { kind: "customer", id: "b" })).toBe(true);
  expect(isPinned(pins, { kind: "plan", id: "b" })).toBe(false);
  for (let i = 0; i < 30; i++) pins = pin(pins, visit(`x${i}`));
  expect(pins.length).toBe(cap);
});

test("removing and renaming change only the record named", () => {
  const list = [visit("a"), visit("b")];
  expect(ids(removeRecord(list, { kind: "customer", id: "a" }))).toEqual(["b"]);
  expect(removeRecord(list, { kind: "customer", id: "z" })).toBe(list);
  expect(rename(list, { kind: "customer", id: "b" }, "Bea")[1].name).toBe("Bea");
  expect(rename(list, { kind: "customer", id: "b" }, "Name b")).toBe(list);
});

test("a stored list that isn't one gives an empty one, and bad entries drop out", () => {
  expect(toVisits(null)).toEqual([]);
  expect(toVisits("not a list")).toEqual([]);
  expect(toVisits({ a: 1 })).toEqual([]);
  const found = [visit("a"), { kind: "spaceship", id: "b", name: "B", at: 1 }, { kind: "plan", id: "", name: "C", at: 1 }, null, visit("a"), visit("c")];
  expect(ids(toVisits(found))).toEqual(["a", "c"]);
  expect(toVisits(Array.from({ length: 30 }, (_, i) => visit(String(i)))).length).toBe(cap);
});

test("only a record's own page names a record", () => {
  expect(recordAt("/customers/abc")).toEqual({ kind: "customer", id: "abc" });
  expect(recordAt("/documents/d1")).toEqual({ kind: "document", id: "d1" });
  expect(recordAt("/customers/abc/edit")).toBeNull();
  expect(recordAt("/customers/new")).toBeNull();
  expect(recordAt("/plans/compare")).toBeNull();
  expect(recordAt("/tasks/group")).toBeNull();
  expect(recordAt("/activities/a1")).toBeNull();
  expect(recordAt("/customers")).toBeNull();
  expect(recordAt("/")).toBeNull();
  expect(hrefOf({ kind: "policy", id: "p1" })).toBe("/policies/p1");
});

test("time reads as words", () => {
  const now = 1_000_000_000_000;
  expect(ago(now - 20_000, now)).toBe("just now");
  expect(ago(now - 10 * 60_000, now)).toBe("10 min ago");
  expect(ago(now - 3 * 3_600_000, now)).toBe("3 hr ago");
  expect(ago(now - 30 * 3_600_000, now)).toBe("yesterday");
  expect(ago(now - 4 * 86_400_000, now)).toBe("4 days ago");
  expect(ago(now - 8 * 86_400_000, now)).toBe("1 week ago");
  expect(ago(now + 5000, now)).toBe("just now");
});

test("commands for a record open pages that read what they are given", () => {
  const root = join(import.meta.dir, "..");
  const read = (file: string) => readFileSync(join(root, file), "utf8");
  const customer = Object.fromEntries(actionsFor({ kind: "customer", id: "c1", name: "Ann Lee" }));
  expect(Object.keys(customer)).toEqual(["Log activity", "New task", "New policy", "Compare plans", "Add documents", "Edit"]);
  expect(customer["Add documents"]).toBe("/documents/new?kind=customer&id=c1&title=Ann%20Lee");
  // Each query parameter used above is read by the page it opens.
  expect(read("src/lib/activities/ActivityForm.svelte")).toContain('from("customer")');
  expect(read("src/lib/activities/ActivityForm.svelte")).toContain('from("event")');
  expect(read("src/lib/tasks/TaskForm.svelte")).toContain('from("customer")');
  expect(read("src/lib/tasks/TaskForm.svelte")).toContain('from("event")');
  expect(read("src/lib/policies/PolicyForm.svelte")).toContain('searchParams.get("customer")');
  expect(read("src/routes/policies/new/+page.svelte")).toContain('searchParams.get("event")');
  expect(read("src/routes/plans/compare/+page.svelte")).toContain('searchParams.get("customer")');
  expect(read("src/routes/documents/new/+page.svelte")).toContain('searchParams.get("kind")');
  const policy = actionsFor({ kind: "policy", id: "p1", name: "Gold", customer: "c1" });
  expect(policy.map(([t]) => t)).toEqual(["Edit", "Log activity", "Add documents"]);
  expect(Object.fromEntries(policy)["Log activity"]).toBe("/activities/new?customer=c1");
  expect(actionsFor({ kind: "policy", id: "p1" }).map(([t]) => t)).toEqual(["Edit", "Add documents"]);
  expect(Object.fromEntries(actionsFor({ kind: "event", id: "e1" }))["New policy"]).toBe("/policies/new?event=e1");
  // Every address is a real page.
  for (const kind of ["customer", "policy", "plan", "event", "task", "document"] as const) {
    for (const [, to] of actionsFor({ kind, id: "x" })) {
      const route = to.split("?")[0].replace(/\/x(?=\/|$)/, "/[id]");
      expect(() => read(`src/routes${route}/+page.svelte`)).not.toThrow();
    }
  }
});

test("records removed from storage meanwhile drop out, and nothing else does", () => {
  const before = [visit("a"), visit("b"), visit("c")];
  const stored = [visit("a"), visit("c")];
  // "d" was added on screen and isn't saved yet, so it stays.
  const onScreen = [visit("d"), ...before];
  expect(ids(catchUp(onScreen, before, stored).shown)).toEqual(["d", "a", "c"]);
  expect(catchUp(onScreen, before, before).shown).toBe(onScreen);
  expect(catchUp(before, before, before.map((v) => ({ ...v }))).shown).toBe(before);
  // After a save, what was sent and isn't stored (gone or in Trash) leaves the screen, and a newer change stays.
  const sent = [visit("a"), visit("b")];
  expect(ids(catchUp([visit("e"), ...sent], sent, [visit("a")]).shown)).toEqual(["e", "a"]);
});

test("records brought back elsewhere show again, and changes not saved yet stay", () => {
  const before = [visit("a"), visit("c")];
  // Undo or Restore put "b" back. Another window renamed "c".
  const stored = [visit("a"), visit("b"), visit("c", 0, "Cy")];
  const { shown, seen } = catchUp(before, before, stored);
  expect(shown).toEqual(stored);
  // What this window shows is what it has seen, so its next save doesn't take "b" out.
  expect(ids(seen)).toEqual(["a", "b", "c"]);
  // A visit made here goes first, a removal made here stays out, and a rename made here wins.
  const onScreen = [visit("n", 5), visit("c", 0, "Mine")];
  const caught = catchUp(onScreen, before, stored);
  expect(caught.shown).toEqual([visit("n", 5), visit("c", 0, "Mine"), visit("b")]);
  // "a" was taken out here, so it counts as seen and the next save removes it.
  expect(ids(caught.seen)).toEqual(["a", "b", "c"]);
  // A record visited again here moves to the front, ahead of storage's order.
  expect(ids(catchUp([visit("c", 9), visit("a")], before, stored).shown)).toEqual(["c", "a", "b"]);
});

test("a full list shows only 20, and the rest isn't counted as seen", () => {
  const stored = Array.from({ length: cap }, (_, i) => visit(`s${i}`));
  const { shown, seen } = catchUp([visit("new")], [], stored);
  expect(shown.length).toBe(cap);
  expect(shown[0].id).toBe("new");
  // The last stored record was pushed off screen. It isn't in `seen`, so a save doesn't remove it from storage.
  expect(seen.length).toBe(cap - 1);
  expect(ids(seen)).not.toContain(`s${cap - 1}`);
});

test("a search result is a record when its kind is one", () => {
  expect(hitRecord({ kind: "plan", id: "p1", title: "Gold" }, 5)).toEqual({ kind: "plan", id: "p1", name: "Gold", at: 5 });
  expect(hitRecord({ kind: "activity", id: "a1", title: "Call" }, 5)).toBeNull();
});

test("a record that is gone is read again, never written out, and Clear recent empties the list outright", () => {
  const source = readFileSync(join(import.meta.dir, "../src/lib/app/recents.svelte.ts"), "utf8");
  const forget = source.slice(source.indexOf("async forget("), source.indexOf("isPinned = "));
  // Writing a removal here would unpin a record that is only in Trash, or that another window restored.
  expect(forget).not.toContain("#set(");
  expect(forget).toContain("#queue(which, false)");
  expect(source).toContain('this.#queue("recent", true, true)');
  expect(source).toContain('call<unknown>("visits_save", { which, list: sent, before: this.#stored[which], clear })');
});
