// What a list showed, so going back finds it the same. It lives in memory and ends with the lock.
const kept = new Map<string, unknown>();

export const recall = <T>(name: string): T | undefined => kept.get(name) as T | undefined;
export const keep = (name: string, value: unknown) => void kept.set(name, value);
