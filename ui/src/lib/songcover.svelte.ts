// The picture of a song's card. One uploaded as a video comes with a frame of it, small and wide: its
// record's cover is shown instead, or its artist's photo when there is no good cover (Rust
// `covers.rs`). A shelf of videos keeps the frames, which are what tells one from another.
//
// Asked for once a card's frame has loaded, so only for the cards that come near the screen.
import * as api from './api';
import type { SongItem } from './api';

const better = $state<Record<string, string>>({});
const asked = new Set<string>();

const isFrame = (url: string | undefined | null) => /^https:\/\/i\d?\.ytimg\.com\//.test(url ?? '');

/** The picture to draw for a song: the better one once known, or the one it came with. */
export const songPicture = (id: string | undefined, url: string | undefined): string | undefined =>
	(id && isFrame(url) && better[id]) || url;

/** For a card whose picture failed for good: back to the one it came with, if it was not that one. */
export function dropCover(id: string | undefined): boolean {
	if (!id || !better[id]) return false;
	delete better[id];
	return true;
}

/** For a card's `onload`. */
export function seekCover(song: SongItem | undefined): void {
	if (!song || !isFrame(song.thumbnail) || asked.has(song.video_id)) return;
	const id = song.video_id;
	asked.add(id);
	api
		.songCover(song)
		.then((url) => {
			if (url) better[id] = url;
		})
		// Offline, or the store is busy: the next card of it asks again.
		.catch(() => asked.delete(id));
}
