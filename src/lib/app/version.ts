import { version } from "../../../src-tauri/tauri.conf.json";

/** "0.1.0-beta.6" as people read it: "0.1.0 beta 6". The Mac and iOS apps show the same words. */
export function versionWords(v: string) {
  return v.replace(/-(alpha|beta|rc)\.(\d+)$/, " $1 $2");
}

/** The version this build was made from, as Settings shows it. */
export const shownVersion = versionWords(version);
