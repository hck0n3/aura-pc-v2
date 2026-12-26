import { convertFileSrc } from '@tauri-apps/api/core';

/** From this size on, a square slot needs more than the 225 lines a video's frame comes with. */
const FRAME_FROM = 320;

// Rewrite a Google image URL to (about) the pixel size a slot actually renders, so WebKitGTK
// doesn't decode a 544px (or 1080p) image for a 40px row. Only lh3/yt3 googleusercontent-style
// URLs carry the size in the URL (`=w544-h544` / `=s576` suffixes), and Apple's covers in the file
// name. A video's i.ytimg thumb has its sizes as separate files that can 404, so only a slot that
// shows it larger than it is swaps one (see below); anything else is returned unchanged.
export function thumb(url: string | undefined | null, px: number): string | undefined {
	if (!url) return undefined;
	// Local library artwork is a path on this machine, not a URL. The webview can't open a bare
	// path, so hand it through Tauri's asset protocol. Kept here rather than at the command
	// boundary so what gets stored (queue, Shortcuts) stays the real path — which is also what
	// MPRIS needs.
	//
	// A tile's comes at a tile's size (Rust `small_covers.rs`): one inside a file can be thousands of pixels
	// wide, and a grid shows a hundred at once.
	if (url.startsWith('/') || /^[A-Za-z]:[\\/]/.test(url) || url.startsWith('\\\\'))
		return convertFileSrc(url, px <= 480 ? 'auracover' : 'asset');
	// Every InnerTube reply, /player included, tops a video's thumbs out at 426x240, which a card or
	// the big player crops square and stretches (#425). Ask for the 1280x720 file instead. Not every
	// video has one: the picture as it came rides along behind the `#`, which is never sent, and
	// `sharpframes.ts` puts it back on a miss, for every <img> of the page.
	const video = /^https:\/\/i\.ytimg\.com\/vi\/([\w-]{11})\/([^?#]*)/.exec(url);
	if (video) {
		const at = (name: string) => `https://i.ytimg.com/vi/${video[1]}/${name}.jpg`;
		const large = video[2] === 'maxresdefault.jpg';
		if (px >= FRAME_FROM) return `${at('maxresdefault')}#${large ? at('mqdefault') : url}`;
		// The large one was stored: a row does not need all of it.
		return large ? at('mqdefault') : url;
	}
	if (/^https:\/\/[\w-]+\.mzstatic\.com\//.test(url))
		return url.replace(/\/\d+x\d+(?:bb|cc|sr)?(?:-\d+)?\.(?:jpg|png|webp)$/, `/${px}x${px}bb.jpg`);
	if (/=w\d+-h\d+/.test(url)) return url.replace(/=w\d+-h\d+/, `=w${px}-h${px}`);
	if (/=s\d+/.test(url)) return url.replace(/=s\d+/, `=s${px}`);
	return url;
}

/** The same for a picture that isn't square (an artist's header): `px` wide, its own proportions. */
export function wideThumb(url: string, px: number): string {
	return url.replace(/=w(\d+)-h(\d+)/, (_, w, h) => `=w${px}-h${Math.round((px * h) / w)}`);
}

// i.ytimg answers a size it doesn't have with a 404 *and* a 120x90 grey picture, which a webview
// may load without firing `error`. Read that picture as the miss it is.
export const isMissingThumb = (e: Event) => missingThumb(e.currentTarget as HTMLImageElement);
export const missingThumb = (img: HTMLImageElement) =>
	img.naturalWidth === 120 && img.naturalHeight === 90;

/** The picture `thumb` sent along with a video's large frame, for when there is no large one. */
export const smallFrame = (src: string): string | undefined =>
	/^https:\/\/i\.ytimg\.com\/vi\/[\w-]{11}\/maxresdefault\.jpg#(https:\/\/.+)$/.exec(src)?.[1];
