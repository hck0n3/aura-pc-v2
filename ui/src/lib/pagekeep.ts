// Pages kept on this computer between visits and between sessions, so one opened before shows at once
// while YouTube is asked again, as Aura on Android does (`OnlinePlaylistKept`). IndexedDB and not the
// memory cache (`pagecache.ts`), which holds five minutes of one session.
//
// What a page holds belongs to the account that saw it: `forgetPages` on every account change.
import type { HomePage, PlaylistPage } from './api';

const DB = 'aura-pages';
const STORE = 'pages';
const MAX_PAGES = 300;
/** Past this a page is not shown again, only asked for. */
const MAX_AGE_MS = 30 * 24 * 3600_000;
/** A whole playlist is trusted past its first page for this long (Android's `CHECK_EVERY_MS`). */
export const WHOLE_FOR_MS = 24 * 3600_000;
/** Rows kept of a playlist that isn't whole: YouTube's own first page. */
const FIRST_ROWS = 100;
/** Longer lists than this are read again rather than kept. */
const MAX_ROWS = 2_000;
const WRITE_AFTER_MS = 1_500;

// Lists built on this machine open from it already (`isLocalId`, the backend's own lists).
const KEEP = /^(home$|home:|moods:|list:|artist:|(album|playlist):(?!AURA|LOCAL))/;
export const keeps = (key: string): boolean => KEEP.test(key);

export interface KeptPage<T> {
	data: T;
	at: number;
	/** Only its first rows are here. */
	part: boolean;
}

/** What goes to disk of a page. The tokens that read on from it are left out: they expire. */
export function toKeep(key: string, data: unknown): { data: unknown; part: boolean } | null {
	if (key.startsWith('playlist:')) {
		const page = data as PlaylistPage;
		if (!page.items?.length || page.items.length > MAX_ROWS) return null;
		if (!page.continuation) return { data: page, part: false };
		const items = page.items.slice(0, FIRST_ROWS);
		return { data: { ...page, items, continuation: undefined }, part: true };
	}
	if (key.startsWith('home')) {
		return { data: { ...(data as HomePage), continuation: undefined }, part: true };
	}
	return { data, part: false };
}

/** Not for a guest: both profiles have the same IndexedDB, so they would find the owner's pages in it
 *  and leave theirs behind (`guest.ts`). */
const usable = (): boolean =>
	typeof indexedDB !== 'undefined' && (globalThis as { __auraGuest?: boolean }).__auraGuest !== true;

let opening: Promise<IDBDatabase | null> | null = null;
/** Null where the webview has no IndexedDB: pages then load as they always did. */
function open(): Promise<IDBDatabase | null> {
	opening ??= new Promise((done) => {
		try {
			const req = indexedDB.open(DB, 1);
			req.onupgradeneeded = () => {
				req.result.createObjectStore(STORE, { keyPath: 'key' }).createIndex('at', 'at');
			};
			req.onsuccess = () => done(req.result);
			req.onerror = req.onblocked = () => done(null);
		} catch {
			done(null);
		}
	});
	return opening;
}

/** Runs `work` on the store and gives what its request answers, or undefined. */
async function on<T>(
	mode: IDBTransactionMode,
	work: (s: IDBObjectStore) => IDBRequest<T> | void
): Promise<T | undefined> {
	const db = await open();
	if (!db) return undefined;
	return new Promise((done) => {
		try {
			const tx = db.transaction(STORE, mode);
			const req = work(tx.objectStore(STORE));
			tx.oncomplete = () => done(req ? req.result : undefined);
			tx.onerror = tx.onabort = () => done(undefined);
		} catch {
			done(undefined);
		}
	});
}

const waiting = new Map<string, ReturnType<typeof setTimeout>>();
let writes = 0;
/** Goes up when pages are dropped, so a write that was already on its way stays out. */
let epoch = 0;

export function keepPage(key: string, data: unknown): void {
	if (!keeps(key) || !usable()) return;
	clearTimeout(waiting.get(key));
	// A long list is put once for every page it walks in: only the last one is written.
	waiting.set(
		key,
		setTimeout(() => {
			waiting.delete(key);
			const kept = toKeep(key, data);
			if (!kept) return;
			// As text: the data can be a Svelte proxy, which IndexedDB refuses to clone.
			const row = { key, at: Date.now(), part: kept.part, text: JSON.stringify(kept.data) };
			const now = epoch;
			on('readwrite', (s) => (now === epoch ? void s.put(row) : undefined));
			if (++writes % 25 === 1) trim();
		}, WRITE_AFTER_MS)
	);
}

export async function keptPage<T>(key: string): Promise<KeptPage<T> | null> {
	if (!keeps(key) || !usable()) return null;
	const row = await on<{ at: number; part: boolean; text: string }>('readonly', (s) => s.get(key));
	if (!row || Date.now() - row.at > MAX_AGE_MS) return null;
	try {
		return { data: JSON.parse(row.text) as T, at: row.at, part: row.part };
	} catch {
		return null;
	}
}

/** Drop a page and every other order of it (`playlist:<id>`, `playlist:<id>:title`, …). */
export function dropPage(key: string): void {
	for (const k of [...waiting.keys()]) {
		if (k === key || k.startsWith(`${key}:`)) {
			clearTimeout(waiting.get(k));
			waiting.delete(k);
		}
	}
	if (!keeps(key) || !usable()) return;
	on('readwrite', (s) => {
		s.delete(key);
		s.delete(IDBKeyRange.bound(`${key}:`, `${key}:\uffff`));
	});
}

export function forgetPages(): void {
	epoch++;
	for (const w of waiting.values()) clearTimeout(w);
	waiting.clear();
	if (usable()) on('readwrite', (s) => void s.clear());
}

/** The oldest pages past `MAX_PAGES` go. */
async function trim(): Promise<void> {
	const count = (await on('readonly', (s) => s.count())) ?? 0;
	let over = count - MAX_PAGES;
	if (over <= 0) return;
	await on('readwrite', (s) => {
		const walk = s.index('at').openCursor();
		walk.onsuccess = () => {
			const c = walk.result;
			if (!c || over-- <= 0) return;
			c.delete();
			c.continue();
		};
	});
}

/** The page kept under `key`, unless `asked`, the request for a new one, is answered first. */
export function keptUntil<T>(key: string, asked: Promise<T>): Promise<KeptPage<T> | null> {
	const none = () => null;
	return Promise.race([keptPage<T>(key), asked.then(none, none)]);
}
