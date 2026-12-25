// The Local tab's shelves: what Aura downloaded (Rust `download_shelves.rs`) with the music of the
// user's own folders added, each song and album once. Pure, so `localshelves.check.ts` runs it.
import type { BrowseItem, LocalShelves, SongItem } from './api';

export type ShelfKind = 'albums' | 'eps' | 'singles' | 'playlists';
export type LocalView = ShelfKind | 'songs' | 'artists';

export type Merged = Record<ShelfKind | 'artists', BrowseItem[]> & { songs: SongItem[] };

interface Library {
	albums: BrowseItem[];
	artists: BrowseItem[];
	songs: SongItem[];
}

export function mergeShelves(down: LocalShelves, own: Library): Merged {
	const covered = new Set(down.covered);
	const ids = new Set(down.songs.map((s) => s.video_id));
	const albums = own.albums.filter((a) => !covered.has(a.id));
	const of = (kind?: 'ep' | 'single') => albums.filter((a) => down.files[a.id] === kind);
	return {
		albums: [...down.albums, ...of()],
		eps: [...down.eps, ...of('ep')],
		singles: [...down.singles, ...of('single')],
		playlists: down.playlists,
		songs: [
			...down.songs,
			...own.songs.filter((s) => !covered.has(s.video_id) && !ids.has(s.video_id))
		],
		artists: withArtists(own.artists, down.songs)
	};
}

/** The artists of the folders, then those there are only downloads of. */
function withArtists(own: BrowseItem[], songs: SongItem[]): BrowseItem[] {
	const named = new Set(own.map((a) => a.title.toLowerCase()));
	const more = new Map<string, BrowseItem>();
	for (const s of songs) {
		const lead = s.artist_runs?.find((r) => r.id);
		const id = lead?.id ?? s.artist_id;
		const title = lead?.text ?? s.artists;
		if (!id || !title || more.has(id) || named.has(title.toLowerCase())) continue;
		more.set(id, { kind: 'artist', id, title, thumbnail: s.thumbnail });
	}
	return [...own, ...more.values()].sort((a, b) => a.title.localeCompare(b.title));
}

/** Whose photo goes on top: the artist with the most songs here. */
export function leadArtist(songs: SongItem[]): string | undefined {
	const count = new Map<string, number>();
	for (const s of songs) {
		const id = s.artist_runs?.find((r) => r.id)?.id ?? s.artist_id;
		if (id) count.set(id, (count.get(id) ?? 0) + 1);
	}
	return [...count].sort((a, b) => b[1] - a[1])[0]?.[0];
}
