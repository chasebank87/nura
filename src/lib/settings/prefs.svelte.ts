import { settings, type Prefs } from "./api";

/** The user's own settings. Defaults hold until the vault opens. */
class Store {
  show_nura = $state(true);
  celebrations = $state(true);
  motion = $state(true);
  cards = $state(true);
  theme = $state<Prefs["theme"]>("system");
  idle_minutes = $state(5);
  lock_grace = $state(60);
  passphrase_confirmed = $state<number | null>(null);
  passphrase_due = $state(false);
  loaded = $state(false);

  load = async () => this.#take(await settings.get());
  save = async (patch: Partial<Prefs>) => this.#take(await settings.save(patch));

  #take(next: Prefs) {
    Object.assign(this, next);
    this.loaded = true;
    document.documentElement.dataset.motion = next.motion ? "on" : "off";
  }
}

export const prefs = new Store();
