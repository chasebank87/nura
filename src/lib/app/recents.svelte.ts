import { call, changed } from "./call";
import { addVisit, cap, catchUp, isPinned, pin, recordAt, removeRecord, rename, toVisits, type Here, type RecordRef, type Visit } from "./recents";

const lists = ["recent", "pins"] as const;
type Which = (typeof lists)[number];

/** Recent and pinned records, kept encrypted in the vault, and the record on screen now. */
class Memory {
  recent = $state.raw<Visit[]>([]);
  pins = $state.raw<Visit[]>([]);
  /** The record whose page is open, once the address names one. Its page adds the name. */
  here = $state.raw<Here | null>(null);
  #loaded: Promise<void> | null = null;
  #writes = Promise.resolve();
  /** Lists that couldn't be read this session. They aren't written, so a failed read never wipes what is stored. */
  #unread = new Set<Which>();
  /** What each list held in the vault when this window last read or wrote it. */
  #stored: Record<Which, Visit[]> = { recent: [], pins: [] };
  /** A record page opened from a Nura button. Its visit isn't recorded (tools.md §5.7, `no_visit`). */
  #skip: RecordRef | null = null;

  /** The next arrival at this record, from a button in the Nura panel, leaves Recents alone. */
  skipVisit(href: string) {
    this.#skip = recordAt(href);
  }

  constructor() {
    // Moving records to Trash or removing them for good takes them out of the stored lists, so the lists on screen catch up.
    changed.addEventListener("change", () => {
      if (!this.#loaded) return;
      for (const which of lists) if (!this.#unread.has(which)) this.#queue(which, false);
    });
  }

  /** Reads both lists once per unlock. Later calls wait for the same read. */
  load(): Promise<void> {
    return (this.#loaded ??= (async () => {
      const read = async (which: Which) => {
        try {
          return toVisits(await call<unknown>("visits_load", { which }));
        } catch {
          this.#unread.add(which);
          return [];
        }
      };
      const [recent, pins] = await Promise.all([read("recent"), read("pins")]);
      this.recent = this.#stored.recent = recent;
      this.pins = this.#stored.pins = pins;
    })());
  }

  /** Called on every navigation. A page that isn't a record clears what the palette offers for one. */
  arrive(path: string) {
    const found = recordAt(path);
    this.here = found && this.here?.kind === found.kind && this.here.id === found.id ? this.here : found;
  }

  /** A record page calls this once its data is loaded, with the name it shows. */
  async remember(record: RecordRef & { name: string; customer?: string }) {
    const name = record.name.trim();
    if (!name) return;
    const ref = { kind: record.kind, id: record.id };
    // The page may finish loading before or after the address is noted, so this checks the address itself.
    const at = recordAt(location.pathname);
    if (at?.kind === ref.kind && at.id === ref.id) this.here = { ...ref, name, customer: record.customer };
    if (this.#skip?.kind === ref.kind && this.#skip.id === ref.id) {
      this.#skip = null;
      return;
    }
    await this.load();
    this.#set("recent", addVisit(this.recent, { ...ref, name, at: Date.now() }));
    this.#set("pins", rename(this.pins, ref, name));
  }

  /**
   * For a record that is gone or in Trash: stops the palette offering it and reads both lists again. It writes nothing,
   * because the vault already hides or drops the record by its state, and a removal from here could unpin a record
   * that is only in Trash, or that another window brought back.
   */
  async forget(record: RecordRef) {
    if (this.here?.kind === record.kind && this.here.id === record.id) this.here = null;
    await this.load();
    for (const which of lists) if (!this.#unread.has(which)) this.#queue(which, false);
  }

  isPinned = (record: RecordRef) => isPinned(this.pins, record);
  /** No more pins fit until one is removed. */
  get full() {
    return this.pins.length >= cap;
  }

  async toggle(record: RecordRef & { name: string }) {
    await this.load();
    const ref = { kind: record.kind, id: record.id };
    this.#set("pins", this.isPinned(ref) ? removeRecord(this.pins, ref) : pin(this.pins, { ...ref, name: record.name, at: Date.now() }));
  }

  /** Empties the stored list outright, records in Trash too, so an Undo can't bring one back into it. */
  async clearRecent() {
    await this.load();
    this.recent = [];
    if (!this.#unread.has("recent")) this.#queue("recent", true, true);
  }

  /** Writes one list in the order changes were made. A failed write keeps the list on screen until the next lock.
   *  A list that failed to load stays on screen only, until the next unlock reads it again. */
  #set(which: Which, next: Visit[]) {
    if (next === this[which]) return;
    this[which] = next;
    if (this.#unread.has(which)) return;
    this.#queue(which, true);
  }

  /**
   * Writes the list if asked, or else reads it. Either way the vault leaves out records that are gone, in Trash,
   * or taken out of the stored list since this window last saw it, in the same step. The list on screen follows,
   * records brought back elsewhere included, and keeps changes made here that aren't saved yet.
   */
  #queue(which: Which, write: boolean, clear = false) {
    this.#writes = this.#writes.then(async () => {
      // A clear sends an empty list, so a visit made while it waits counts as new and the next write keeps it.
      let sent = write ? this[which] : this.#stored[which];
      if (clear) sent = [];
      const stored = toVisits(write
        ? await call<unknown>("visits_save", { which, list: sent, before: this.#stored[which], clear })
        : await call<unknown>("visits_load", { which }));
      // Changes made while this ran stay on screen. The next write sends them.
      const { shown, seen } = catchUp(this[which], sent, stored);
      this[which] = shown;
      this.#stored[which] = seen;
    }).catch(() => {});
  }
}

export const memory = new Memory();
