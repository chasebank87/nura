// Splits `cargo test` into parts for CI, so each job ends well inside its time limit.
//
// Tests that read with Vision take turns behind one lock (scan::tests::one_at_a_time), and Vision on a CI Mac
// reads on the CPU, so they take most of the time. They are spread over the `vision` parts, and each part runs its
// share in a few processes at once: each process has its own lock. The `rest` part is every other test.
//
//   bun scripts/test-parts.ts run rest
//   bun scripts/test-parts.ts run vision 2 --parts 3 --procs 2   (the second of three vision parts)
//   bun scripts/test-parts.ts check --parts 3 --procs 2          (cargo lists what each part would run)
//
// `check` asks cargo itself what the filters of each part select, and fails unless every test that
// `cargo test -- --list` names is in exactly one part.

/** Tests whose names contain one of these read with Vision and take turns. */
export const VISION = ["scan::tests::", "scan::print::", "scan::print_random::", "scan::print_screen::"];

/** Seconds that a test took on a CI runner, the slower of macos-15 and macos-15-intel, three processes at once
 * (CI run 47632780531). The split only needs them roughly right. */
export const COST: Record<string, number> = {
  "scan::print_screen::photos_the_reader_was_not_tuned_on_have_no_silent_mistake": 1129,
  "scan::print_screen::a_photo_of_a_dark_screen_reads_like_paper": 854,
  "scan::print_screen::a_photo_of_excel_on_the_web_reads_like_paper": 489,
  "scan::print_screen::a_photo_of_desktop_excel_reads_like_paper": 417,
  "scan::print_screen::a_photo_of_google_sheets_reads_like_paper": 415,
  "scan::print::tests::a_hard_spreadsheet_print_is_read_without_a_silent_mistake": 372,
  "scan::print_screen::a_scrolled_photo_goes_on_under_the_headings_of_the_one_before": 230,
  // Not yet timed on CI: two portrait photos, measured as about the scrolled one.
  "scan::print_screen::a_photo_that_cuts_off_the_row_numbers_reads_like_paper": 260,
  "scan::print_random::a_random_print_has_no_silent_mistake": 196,
  "scan::print_screen::an_upright_iphone_photo_with_fewer_columns_reads_like_paper": 141,
  "scan::tests::nothing_readable_is_on_disk_and_a_lock_keeps_the_scan": 111,
  "scan::print::tests::lines_that_the_reader_missed_are_listed_and_wait_for_a_decision": 108,
  "scan::tests::a_pdf_is_read_like_paper_and_the_same_layout_is_remembered": 88,
  "scan::tests::hostile_files_are_refused_and_never_crash": 42,
  "scan::tests::a_printed_book_becomes_customers": 42,
  "scan::tests::imported_customers_get_their_zips_from_a_printed_list": 40,
  "scan::tests::a_carrier_export_fills_zips_and_counties_by_member_id_and_street": 36,
  "scan::tests::a_kept_page_has_protected_numbers_painted_over": 31,
};
/** A Vision test that is not in COST. Most of those read one small page or none. */
const UNKNOWN = 15;

export type Plan = { parts: number; procs: number };

export const isVision = (name: string) => VISION.some((v) => name.includes(v));

/** The Vision tests in parts × procs groups: the longest first, each onto the group with the least so far. */
export function groups(names: string[], plan: Plan): string[][] {
  const count = plan.parts * plan.procs;
  const out: string[][] = Array.from({ length: count }, () => []);
  const load: number[] = new Array(count).fill(0);
  const cost = (n: string) => COST[n] ?? UNKNOWN;
  const sorted = [...new Set(names.filter(isVision))].sort((a, b) => cost(b) - cost(a) || a.localeCompare(b));
  for (const name of sorted) {
    const at = load.indexOf(Math.min(...load));
    out[at].push(name);
    load[at] += cost(name);
  }
  return out;
}

/** The `cargo test` arguments of each process of a part. `rest` is one process over every target. */
export function processes(part: string, index: number, names: string[], plan: Plan): string[][] {
  if (part === "rest") return [["--locked", "--", ...VISION.flatMap((v) => ["--skip", v])]];
  if (part !== "vision" || !(index >= 1 && index <= plan.parts)) throw new Error(`there is no part ${part} ${index}`);
  return groups(names, plan)
    .slice((index - 1) * plan.procs, index * plan.procs)
    .filter((g) => g.length > 0)
    // One test at a time in each process, so the log times each test; the processes of a part run at once.
    .map((g) => ["--locked", "--lib", "--", "--test-threads=1", "--exact", ...g]);
}

/** Each test that cargo would run, once for each time, from the output of `--list --format terse`. */
export function listed(out: string): string[] {
  return out
    .split("\n")
    .filter((l) => l.endsWith(": test"))
    .map((l) => l.slice(0, -": test".length));
}

/** What is wrong with the parts: a test that no part runs, or one that runs more than once. */
export function gaps(all: string[], parts: string[][]): string[] {
  const count = (names: string[]) => {
    const m = new Map<string, number>();
    for (const n of names) m.set(n, (m.get(n) ?? 0) + 1);
    return m;
  };
  const want = count(all);
  const got = count(parts.flat());
  const wrong: string[] = [];
  for (const n of new Set([...want.keys(), ...got.keys()])) {
    const [w, g] = [want.get(n) ?? 0, got.get(n) ?? 0];
    if (w !== g) wrong.push(`${n}: listed ${w} times, in the parts ${g} times`);
  }
  return wrong.sort();
}

const tauri = new URL("../src-tauri/", import.meta.url).pathname;

function cargo(args: string[]): string {
  const run = Bun.spawnSync(["cargo", "test", ...args], { cwd: tauri, stderr: "inherit" });
  if (run.exitCode !== 0) throw new Error(`cargo test ${args.join(" ")} failed`);
  return run.stdout.toString();
}

/** Adds the listing flags after `--`, so cargo applies the same filters and prints what they select. */
const listing = (args: string[]) => [...args, "--list", "--format", "terse"];

function lib(): string[] {
  return listed(cargo(listing(["--locked", "--lib", "--"])));
}

function option(args: string[], name: string, fallback: number): number {
  const at = args.indexOf(name);
  return at < 0 ? fallback : Number(args[at + 1]);
}

async function run(each: string[][]): Promise<number> {
  const all = each.map((args, i) => {
    const tag = each.length > 1 ? `[${i + 1}] ` : "";
    process.stdout.write(`${tag}cargo test ${args.join(" ")}\n`);
    const child = Bun.spawn(["cargo", "test", ...args], { cwd: tauri, stdout: "pipe", stderr: "pipe" });
    const copy = async (from: ReadableStream<Uint8Array>, to: { write(s: string): unknown }) => {
      let rest = "";
      for await (const chunk of from.pipeThrough(new TextDecoderStream())) {
        const lines = (rest + chunk).split("\n");
        rest = lines.pop() ?? "";
        for (const line of lines) to.write(`${tag}${line}\n`);
      }
      if (rest) to.write(`${tag}${rest}\n`);
    };
    return Promise.all([copy(child.stdout, process.stdout), copy(child.stderr, process.stderr), child.exited]).then(
      ([, , code]) => code,
    );
  });
  const codes = await Promise.all(all);
  return codes.every((c) => c === 0) ? 0 : 1;
}

if (import.meta.main) {
  const args = process.argv.slice(2);
  const plan = { parts: option(args, "--parts", 1), procs: option(args, "--procs", 1) };
  if (args[0] === "run") {
    const part = args[1];
    const names = part === "rest" ? [] : lib();
    process.exit(await run(processes(part, Number(args[2] ?? 1), names, plan)));
  } else if (args[0] === "check") {
    const all = listed(cargo(listing(["--locked", "--"])));
    const names = lib();
    const parts: string[][] = [];
    const say = (part: string, found: string[]) => {
      process.stdout.write(`${part}: ${found.length} tests\n`);
      parts.push(found);
    };
    say("rest", listed(cargo(listing(processes("rest", 1, names, plan)[0]))));
    for (let i = 1; i <= plan.parts; i++) {
      processes("vision", i, names, plan).forEach((p, j) => say(`vision ${i} process ${j + 1}`, listed(cargo(listing(p)))));
    }
    const wrong = gaps(all, parts);
    process.stdout.write(`${all.length} tests listed, ${parts.flat().length} in the parts\n`);
    for (const w of wrong) process.stdout.write(`${w}\n`);
    process.exit(wrong.length === 0 && all.length > 0 ? 0 : 1);
  } else {
    process.stderr.write("usage: test-parts.ts run rest | run vision <n> --parts N --procs P | check --parts N --procs P\n");
    process.exit(2);
  }
}
