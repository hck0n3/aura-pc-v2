import type { BrowseItem, SongItem } from './api';

const channel = (v: number) => {
	const c = v / 255;
	return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
};
const rgb = (hex: string) => [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16));
const contrast = (c: number[]) =>
	1.05 / (0.2126 * channel(c[0]) + 0.7152 * channel(c[1]) + 0.0722 * channel(c[2]) + 0.05);

/** White's contrast on a `#rrggbb`. */
export const onWhite = (hex: string): number => contrast(rgb(hex));

/** YouTube's colour for a category, darkened only as far as white text needs to read on it. */
export function toneOf(hex: string | null | undefined): string | undefined {
	if (!hex || !/^#[0-9a-f]{6}$/i.test(hex)) return undefined;
	let c = rgb(hex);
	while (contrast(c) < 4.6) c = c.map((v) => Math.floor(v * 0.95));
	return `#${c.map((v) => v.toString(16).padStart(2, '0')).join('')}`;
}

/** The records a list's songs are on, in the list's order, each one once. */
export function albumsOf(songs: SongItem[]): BrowseItem[] {
	const found = new Map<string, BrowseItem>();
	for (const s of songs) {
		if (!s.album_id || !s.album || found.has(s.album_id)) continue;
		found.set(s.album_id, {
			kind: 'album',
			id: s.album_id,
			title: s.album,
			subtitle: s.artists,
			thumbnail: s.thumbnail
		});
	}
	return [...found.values()];
}
