// Second chance for a cover from outside YouTube (podcasts: Apple's and every feed's own host).
//
// The webview downloads pictures on its own connection, and one that fails there can still be
// reachable for the app, which already fetched the show from the same place. So the app asks for it
// once, and only if that fails too does the cover's own `onerror` run and draw its stand-in.
//
// One listener for every surface that draws such a cover (cards, player bar, queue, shortcuts).
import { fetchCover } from './api';

/** Pictures already rescued, as blob addresses. The oldest goes when it is full. */
const MAX = 200;
const rescued = new Map<string, Promise<string>>();
/** Errors sent back to the image after a failed rescue, for its own handler this time. */
const given = new WeakSet<Event>();

/** YouTube's own covers answer an unknown size with a 404, which their callers step down from. */
export const rescuable = (url: string): boolean => {
	try {
		const { protocol, hostname } = new URL(url);
		return (
			/^https?:$/.test(protocol) &&
			// Tauri's own pages and files (`asset.localhost` on Windows), and the loopback proxies.
			!/(^|\.)(localhost|127\.0\.0\.1)$/.test(hostname) &&
			!/(^|\.)(ytimg\.com|ggpht\.com|googleusercontent\.com)$/.test(hostname)
		);
	} catch {
		return false;
	}
};

function rescue(url: string): Promise<string> {
	const known = rescued.get(url);
	if (known) return known;
	const got = fetchCover(url).then((bytes) => URL.createObjectURL(new Blob([bytes])));
	rescued.set(url, got);
	// A failure is not kept: the next time the cover is drawn it is asked for again.
	got.catch(() => rescued.delete(url));
	if (rescued.size > MAX) {
		const [oldest, blob] = rescued.entries().next().value!;
		rescued.delete(oldest);
		blob.then((b) => URL.revokeObjectURL(b)).catch(() => {});
	}
	return got;
}

/** For `onMount`: watch every image on the page until the page goes. */
export function rescueCovers(): () => void {
	const onError = (e: Event) => {
		const img = e.target;
		if (!(img instanceof HTMLImageElement) || given.has(e)) return;
		const url = img.src;
		if (!rescuable(url)) return;
		// Before the image's own handler, which would already swap or drop it.
		e.stopImmediatePropagation();
		rescue(url).then(
			(blob) => {
				if (img.src !== url) return; // drawing something else by now
				img.removeAttribute('srcset');
				img.src = blob;
			},
			() => {
				if (img.src !== url) return;
				const again = new Event('error');
				given.add(again);
				img.dispatchEvent(again);
			}
		);
	};
	// `error` doesn't bubble, but it is captured on the way down.
	window.addEventListener('error', onError, true);
	return () => window.removeEventListener('error', onError, true);
}
