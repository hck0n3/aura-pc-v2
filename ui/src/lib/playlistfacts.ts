import type { SongItem } from './api';

export interface TopArtist {
	id: string;
	name: string;
	songs: number;
}

/** Whose songs a list holds, the most first. A song counts once for each artist it credits; one
 *  whose artist has no page is left out. */
export function topArtists(items: SongItem[]): TopArtist[] {
	const found = new Map<string, TopArtist>();
	for (const song of items) {
		const credited = new Map(
			(song.artist_runs?.length
				? song.artist_runs
				: [{ text: song.artists, id: song.artist_id }]
			).flatMap((r) => (r.id ? [[r.id, r.text.trim()] as const] : []))
		);
		for (const [id, name] of credited) {
			const known = found.get(id);
			if (known) known.songs++;
			else found.set(id, { id, name, songs: 1 });
		}
	}
	return [...found.values()].sort((a, b) => b.songs - a.songs);
}
