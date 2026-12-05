// Which device Nura runs on, for wording and for the few features that differ.
// An iPad reports a Mac browser, so a touch screen tells them apart. A Mac has no touch screen.

const agent = typeof navigator === "undefined" ? "" : navigator.userAgent;
const touch = typeof navigator !== "undefined" && navigator.maxTouchPoints > 1;

export const phone = /iPhone|iPod/.test(agent);
/** iPhone or iPad. These have no save panel, no folder picker and no scheduled backups. */
export const ios = phone || /iPad/.test(agent) || (/Macintosh/.test(agent) && touch);
/** "Mac", "iPhone" or "iPad". */
export const device = phone ? "iPhone" : ios ? "iPad" : "Mac";
/** "this Mac", for sentences such as "The copy stays on this Mac". */
export const here = `this ${device}`;

/** The button that leads to the save panel, or to the share sheet on iPhone and iPad. */
export const saveAction = ios ? "Share" : "Choose where to save";
/** What a finished export did. The share sheet can send a file as well as save it. */
export const saved = ios ? "Exported" : "Saved";
