// The links Aura shares, the same ones Aura on Android sends (`ShareLinks.kt`): song.link opens the
// song in whichever service the other person uses. It resolves the address itself, so nothing is
// asked of it from here. It knows songs and albums; an artist or a playlist goes through it too,
// and Aura on the other end opens it as itself.
//
// Pure, so `sharelinks.check.ts` can run it under plain Node.
const YTM = 'https://music.youtube.com';
const SONG_LINK = 'https://song.link';

/** `start`: seconds into a song. `albumList`: the album's `OLAK5uy_…` id, when it is known. */
export function shareLink(
	item: { kind: string; id: string },
	songLink: boolean,
	start?: number | null,
	albumList?: string
): string {
	// Playlist browseIds carry a `VL` prefix that the watch/playlist URLs don't take.
	const id = item.id.replace(/^VL/, '');
	if (item.kind === 'song') {
		// song.link has nowhere to put the time.
		if (start && start > 0) return `${YTM}/watch?v=${id}&t=${Math.floor(start)}`;
		return songLink ? `${SONG_LINK}/y/${id}` : `${YTM}/watch?v=${id}`;
	}
	if (item.kind === 'artist') return via(`${YTM}/channel/${id}`, songLink);
	if (item.kind === 'album') {
		// song.link only finds an album by its playlist address; YouTube Music opens either.
		const list = songLink && albumList;
		return via(list ? `${YTM}/playlist?list=${albumList}` : `${YTM}/browse/${id}`, songLink);
	}
	return via(`${YTM}/playlist?list=${id}`, songLink);
}

const via = (url: string, songLink: boolean) => (songLink ? `${SONG_LINK}/${url}` : url);
