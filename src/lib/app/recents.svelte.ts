import { call, changed } from "./call";
import { addVisit, cap, dropLost, isPinned, parseVisits, pin, recordAt, removeRecord, rename, type Here, type RecordRef, type Visit } from "./recents";

const keys = { recent: "recent:v1", pins: "pins:v1" } as const;
type Which = keyof typeof keys;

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

  constructor() {
    // Removing records for good takes them out of the stored lists, so the lists on screen catch up.
    changed.addEventListener("change", () => {
      if (!this.#loaded) return;
      for (const which of Object.keys(keys) as Which[]) if (!this.#unread.has(which)) this.#queue(which, false);
    });
  }

  /** Reads both lists once per unlock. Later calls wait for the same read. */
  load(): Promise<void> {
    return (this.#loaded ??= (async () => {
      const read = async (which: Which) => {
        try {
          return await call<string | null>("draft_load", { key: keys[which] });
        } catch {
          this.#unread.add(which);
          return null;
        }
      };
      const [recent, pins] = await Promise.all([read("recent"), read("pins")]);
      this.recent = this.#stored.recent = parseVisits(recent);
      this.pins = this.#stored.pins = parseVisits(pins);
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
    await this.load();
    this.#set("recent", addVisit(this.recent, { ...ref, name, at: Date.now() }));
    this.#set("pins", rename(this.pins, ref, name));
  }

  /** Drops a record that no longer exists from both lists, and from what the palette offers. */
  async forget(record: RecordRef) {
    if (this.here?.kind === record.kind && this.here.id === record.id) this.here = null;
    await this.load();
    this.#set("recent", removeRecord(this.recent, record));
    this.#set("pins", removeRecord(this.pins, record));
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

  async clearRecent() {
    await this.load();
    this.#set("recent", []);
  }

  /** Writes one list in the order changes were made. A failed write keeps the list on screen until the next lock.
   *  A list that failed to load stays on screen only, until the next unlock reads it again. */
  #set(which: Which, next: Visit[]) {
    if (next === this[which]) return;
    this[which] = next;
    if (this.#unread.has(which)) return;
    this.#queue(which, true);
  }

  /** Reads the stored list first and drops records removed for good meanwhile, then writes the list if asked. */
  #queue(which: Which, write: boolean) {
    this.#writes = this.#writes.then(async () => {
      const stored = parseVisits(await call<string | null>("draft_load", { key: keys[which] }));
      this[which] = dropLost(this[which], this.#stored[which], stored);
      this.#stored[which] = stored;
      if (!write) return;
      const next = this[which];
      await call<void>("draft_save", { key: keys[which], body: next.length ? JSON.stringify(next) : null });
      this.#stored[which] = next;
    }).catch(() => {});
  }
}

export const memory = new Memory();
