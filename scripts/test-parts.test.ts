// The CI parts of `cargo test`: scripts/test-parts.ts. CI also asks cargo what each part runs.
import { expect, test } from "bun:test";
import { COST, gaps, groups, isVision, listed, processes } from "./test-parts";

const names = [
  "app::tests::one",
  "scan::layout::tests::cheap",
  "scan::tests::fill_review_is_idempotent",
  "scan::print::tests::a_hard_spreadsheet_print_is_read_without_a_silent_mistake",
  "scan::print_random::a_random_print_has_no_silent_mistake",
  "scan::print_screen::a_photo_of_a_dark_screen_reads_like_paper",
  "scan::print_screen::a_photo_of_excel_on_the_web_reads_like_paper",
  "scan::print_screen::photos_the_reader_was_not_tuned_on_have_no_silent_mistake",
  "sync::coverage::every_command_stamps_every_synced_column_it_changes",
];

test("only tests that read take turns", () => {
  expect(names.filter(isVision)).toEqual(names.slice(2, 8));
});

test("every Vision test is in exactly one group, and the costliest are apart", () => {
  const plan = { parts: 2, procs: 2 };
  const all = groups(names, plan);
  expect(all).toHaveLength(4);
  expect(all.flat().sort()).toEqual(names.filter(isVision).sort());
  const costly = Object.entries(COST)
    .sort((a, b) => b[1] - a[1])
    .slice(0, 2)
    .map(([n]) => n);
  expect(all.findIndex((g) => g.includes(costly[0]))).not.toBe(all.findIndex((g) => g.includes(costly[1])));
});

test("the vision parts together hold every group, and rest skips what they run", () => {
  const plan = { parts: 3, procs: 2 };
  const run = [1, 2, 3].flatMap((i) => processes("vision", i, names, plan));
  const named = run.flatMap((args) => args.slice(args.indexOf("--exact") + 1));
  expect(named.sort()).toEqual(names.filter(isVision).sort());
  for (const args of run) expect(args.slice(0, 5)).toEqual(["--locked", "--lib", "--", "--test-threads=1", "--exact"]);
  const rest = processes("rest", 1, names, plan)[0];
  expect(rest.filter((a) => a !== "--skip").slice(2)).toEqual(["scan::tests::", "scan::print::", "scan::print_random::", "scan::print_screen::"]);
  expect(() => processes("vision", 4, names, plan)).toThrow();
});

test("a missing or doubled test is named", () => {
  const out = "app::tests::one: test\nscan::tests::a: test\n\n2 tests, 0 benchmarks\n";
  const all = listed(out);
  expect(all).toEqual(["app::tests::one", "scan::tests::a"]);
  expect(gaps(all, [["app::tests::one"], ["scan::tests::a"]])).toEqual([]);
  expect(gaps(all, [["app::tests::one"], []])).toEqual(["scan::tests::a: listed 1 times, in the parts 0 times"]);
  expect(gaps(all, [["app::tests::one", "scan::tests::a"], ["scan::tests::a"]])).toEqual([
    "scan::tests::a: listed 1 times, in the parts 2 times",
  ]);
});
