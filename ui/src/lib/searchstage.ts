// What the search field lays out while a search is typed: the best match at its largest, and around it
// the music of whose it is. YouTube Music's suggestions are three or four rows; the rest is the
// artist's own page, so typing makes no searches of its own.
import type { ArtistPage, BrowseItem, SearchResults, SongItem } from './api';

export interface SearchStage {
	hero: BrowseItem;
	songs: BrowseItem[];
	albums: BrowseItem[];
	/** Of one kind, playlists or artists: they share a heading. */
	lists: BrowseItem[];
}

const SONGS = 4;
const ALBUMS = 3;
const LISTS = 2;

/** Whose page fills in the rest: the best match itself, else who it is by, else an artist offered. */
export function stageArtist(items: BrowseItem[]): string | undefined {
	const hero = items[0];
	if (!hero) return undefined;
	if (hero.kind === 'artist') return hero.id;
	return (
		hero.artistRuns?.find((r) => r.id)?.id ?? items.find((i) => i.kind === 'artist')?.id ?? undefined
	);
}

/** A song row of an artist's page as a card, with all it needs to play and to open its links. */
const card = (s: SongItem): BrowseItem => ({
	kind: 'song',
	id: s.video_id,
	title: s.title,
	subtitle: s.artists,
	artistRuns: s.artist_runs,
	duration: s.duration,
	albumId: s.album_id,
	thumbnail: s.thumbnail,
	explicit: s.explicit,
	isUpload: s.is_upload
});

export function stageOf(items: BrowseItem[], page: ArtistPage | null): SearchStage | null {
	const [hero, ...rest] = items;
	if (!hero) return null;
	const more = page?.sections.flatMap((s) => s.items) ?? [];
	const seen = new Set([hero.id]);
	const take = (list: BrowseItem[], most: number) => {
		const out: BrowseItem[] = [];
		for (const i of list) {
			if (out.length === most) break;
			if (seen.has(i.id)) continue;
			seen.add(i.id);
			out.push(i);
		}
		return out;
	};
	const of = (list: BrowseItem[], kind: BrowseItem['kind']) => list.filter((i) => i.kind === kind);
	const songs = take([...of(rest, 'song'), ...(page?.topSongs ?? []).map(card)], SONGS);
	const albums = take([...of(rest, 'album'), ...of(more, 'album')], ALBUMS);
	// What was suggested is never left out for what the page has.
	const people = of(rest, 'artist');
	const playlists = [...of(rest, 'playlist'), ...of(more, 'playlist')];
	const lists = people.length
		? take([...people, ...of(more, 'artist')], LISTS)
		: playlists.length
			? take(playlists, LISTS)
			: take(of(more, 'artist'), LISTS);
	return { hero, songs, albums, lists };
}

/** The results of a search YouTube Music refused, out of what its suggestions name and the same page.
 *  `null`: nothing was suggested either. */
export function resultsOf(items: BrowseItem[], page: ArtistPage | null): SearchResults | null {
	const [hero, ...rest] = items;
	if (!hero) return null;
	const seen = new Set([hero.id]);
	const all = [
		...rest,
		...(page?.topSongs ?? []).map(card),
		...(page?.sections.flatMap((s) => s.items) ?? [])
	].filter((i) => !seen.has(i.id) && !!seen.add(i.id));
	const of = (kind: BrowseItem['kind']) => all.filter((i) => i.kind === kind);
	return {
		top: [hero],
		songs: of('song'),
		albums: of('album'),
		artists: of('artist'),
		playlists: of('playlist')
	};
}
