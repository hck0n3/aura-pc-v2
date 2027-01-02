// Keyed in-memory cache for browse pages: show instantly on revisit, revalidate in background.
// Data is copied into each page's own $state, so no reactivity is needed here.
// What goes in here is also kept on disk for the next session (`pagekeep.ts`).
import { dropPage, keepPage } from './pagekeep';

const TTL_MS = 5 * 60_000; // YouTube browse data is stable on this horizon
// Community cards each cache the playlist they preview, so a scrolled shelf alone can fill 20 slots.
const MAX_ENTRIES = 80;

const store = new Map<string, { data: unknown; at: number }>();

export function getCached<T>(key: string): T | null {
	const e = store.get(key);
	if (!e) return null;
	if (Date.now() - e.at > TTL_MS) {
		store.delete(key);
		return null;
	}
	return e.data as T;
}

export function putCached(key: string, data: unknown): void {
	if (store.size >= MAX_ENTRIES && !store.has(key)) {
		// Map iterates in insertion order — evict the oldest entry.
		const oldest = store.keys().next().value;
		if (oldest !== undefined) store.delete(oldest);
	}
	store.delete(key); // re-insert so revalidated entries move to the back
	store.set(key, { data, at: Date.now() });
	keepPage(key, data);
}

/** An artist followed, or no longer followed, on another device: their page here says so too. */
export function noteFollowed(channelId: string, subscribed: boolean): void {
	for (const [key, e] of store) {
		if (!key.startsWith('artist:') || (e.data as { channelId?: string }).channelId !== channelId)
			continue;
		e.data = { ...(e.data as object), subscribed };
		keepPage(key, e.data);
	}
}

/** Library ▸ Songs, shared: every write that changes what's in that list has to drop it. */
export const LIBRARY_SONGS_KEY = 'library:songs';

export function invalidateCached(key: string): void {
	store.delete(key);
	dropPage(key);
}

/** Every entry under a key, whatever was appended to it. A playlist is cached once per sort order
 *  (`playlist:<id>`, `playlist:<id>:title:desc`, ...), so dropping the one on screen leaves the
 *  other orders holding rows the user has just removed, and changing the sort brings them back. */
export function invalidateCachedPrefix(prefix: string): void {
	for (const key of [...store.keys()]) {
		if (key === prefix || key.startsWith(`${prefix}:`)) store.delete(key);
	}
	dropPage(prefix);
}

/** Drop everything in memory. An account change drops what is on disk too (`forgetPages`). */
export function clearCached(): void {
	store.clear();
}
