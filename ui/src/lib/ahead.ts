// A page asked for before it is opened. Resting the pointer on a card, or pressing it, starts the
// request its page would make, so the click finds it answered or on its way.
import * as api from './api';
import type { BrowseItem } from './api';
import { getCached } from './pagecache';

/** Resting this long on a card is meaning to open it; crossing it on the way elsewhere is not. */
const REST_MS = 120;
/** An answer older than this is asked for again. */
const FRESH_MS = 15_000;
const MAX_RUNNING = 2;
const MAX_KEPT = 20;

const asked = new Map<string, { at: number; page: Promise<unknown> }>();
let running = 0;

/** The page under `key`: the request already made for it, or `fetch`. */
export function take<T>(key: string, fetch: () => Promise<T>): Promise<T> {
	const early = asked.get(key);
	asked.delete(key);
	if (!early || Date.now() - early.at > FRESH_MS) return fetch();
	// One that failed ahead of the click gets its real try now.
	return (early.page as Promise<T>).catch(fetch);
}

/** Answers asked as another account, or before something changed them. */
export function forgetAhead(): void {
	asked.clear();
}

/** The request behind a page's address, under the key the page caches it by. */
export function request(href: string): { key: string; fetch: () => Promise<unknown> } | null {
	const [path, query] = href.split('?');
	const [, route, raw] = path.split('/');
	if (!raw || query) return null;
	const id = decodeURIComponent(raw);
	if (api.isLocalId(id) || id === api.ON_REPEAT_ID) return null; // on this machine already, or built from many searches
	if (route === 'playlist') return { key: `playlist:${id}`, fetch: () => api.getPlaylist(id) };
	if (route === 'album') return { key: `album:${id}`, fetch: () => api.getAlbum(id) };
	if (route === 'artist' && id.startsWith('UC'))
		return { key: `artist:${id}`, fetch: () => api.getArtist(id) };
	return null;
}

function ask(href: string): void {
	const r = request(href);
	if (!r || running >= MAX_RUNNING || getCached(r.key)) return;
	const early = asked.get(r.key);
	if (early && Date.now() - early.at < FRESH_MS) return;
	running++;
	const page = r.fetch().finally(() => running--);
	page.catch(() => {}); // told by the page, if it is opened
	asked.delete(r.key);
	asked.set(r.key, { at: Date.now(), page });
	if (asked.size > MAX_KEPT) asked.delete(asked.keys().next().value!);
}

const hrefAt = (target: EventTarget | null): string | null => {
	const el = target instanceof Element ? target.closest<HTMLElement>('[data-open], a[href]') : null;
	return el ? (el.dataset.open ?? el.getAttribute('href')) : null;
};

/** Watch every card and link under `node` (`{@attach aheadOf}`). */
export function aheadOf(node: HTMLElement) {
	let resting: ReturnType<typeof setTimeout> | undefined;
	let over: string | null = null;
	const onOver = (e: Event) => {
		const href = hrefAt(e.target);
		if (href === over) return;
		over = href;
		clearTimeout(resting);
		if (href) resting = setTimeout(() => ask(href), REST_MS);
	};
	const onOut = () => {
		over = null;
		clearTimeout(resting);
	};
	const onDown = (e: PointerEvent) => {
		const href = e.button === 0 && hrefAt(e.target);
		if (href) ask(href);
	};
	node.addEventListener('pointerover', onOver, { passive: true });
	node.addEventListener('pointerleave', onOut, { passive: true });
	node.addEventListener('pointerdown', onDown, { passive: true });
	return () => {
		onOut();
		node.removeEventListener('pointerover', onOver);
		node.removeEventListener('pointerleave', onOut);
		node.removeEventListener('pointerdown', onDown);
	};
}

// The card a page was opened from: its title and cover head the page while the songs come in.
let opened: BrowseItem | null = null;
export function noteOpened(item: BrowseItem): void {
	opened = item;
}
export const openedFrom = (id: string): BrowseItem | null => (opened?.id === id ? opened : null);
