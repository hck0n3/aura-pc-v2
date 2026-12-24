// The genre and the year of a song, which YouTube's rows leave out of most lists (Rust:
// song_facts.rs, which keeps every answer). Rows ask as they come on screen and the questions go out
// in batches, so a playlist of thousands only ever asks about what is looked at. A song nobody has
// an answer for shows nothing.
import * as api from './api';
import type { SongItem } from './api';
import { t, type TranslationKey } from './i18n.svelte';

const BATCH = 12;
/** Rows land together, and a fast scroll passes over most of them. */
const GATHER_MS = 250;
/** iTunes takes so many questions a minute (music_facts.rs): what it left out is asked again then. */
const AGAIN_MS = 61_000;
const MAX_ROUNDS = 5;

class Known {
	/** By `genreKey`. Empty: nobody knows. */
	genres = $state<Record<string, string>>({});
	/** By album id. */
	years = $state<Record<string, string>>({});
}
const known = new Known();

/** Name or album id → times asked. */
const asked = new Map<string, number>();
const names = new Map<string, string>();
const albums = new Map<string, string | undefined>();
let timer: ReturnType<typeof setTimeout> | undefined;

const lead = (song: SongItem): string =>
	(song.artist_runs?.find((r) => r.id)?.text ?? (song.artist_runs?.length ? '' : song.artists)).trim();
const genreKey = (name: string): string => name.toLowerCase();

export const yearOf = (song: SongItem): string =>
	song.year ?? (song.album_id ? known.years[song.album_id] : undefined) ?? '';
export const genreOf = (song: SongItem): string => genreLabel(known.genres[genreKey(lead(song))]);

/** A row on screen wants its genre and year. */
export function want(song: SongItem) {
	if (api.isLocalId(song.video_id)) return;
	const name = lead(song);
	if (name && !(genreKey(name) in known.genres) && !asked.has(genreKey(name))) names.set(genreKey(name), name);
	const album = song.album_id;
	if (!song.year && album?.startsWith('MPRE') && !(album in known.years) && !asked.has(album))
		albums.set(album, song.album);
	if (names.size || albums.size) timer ??= setTimeout(ask, GATHER_MS);
}

/** The last ones wanted are the ones on screen now. */
function take<V>(from: Map<string, V>): [string, V][] {
	const batch = [...from].slice(-BATCH);
	for (const [k] of batch) {
		from.delete(k);
		asked.set(k, (asked.get(k) ?? 0) + 1);
	}
	return batch;
}

async function ask() {
	const [who, which] = [take(names), take(albums)];
	const [genres, years]: Record<string, string>[] = await Promise.all([
		who.length ? api.artistGenres(who.map(([, n]) => n)).catch(() => ({})) : {},
		which.length ? api.albumYears(which.map(([id, title]) => ({ id, title }))).catch(() => ({})) : {}
	]);
	for (const [n, g] of Object.entries(genres)) known.genres[genreKey(n)] = g;
	Object.assign(known.years, years);
	const unanswered = who.filter(([k]) => !(k in known.genres) && asked.get(k)! < MAX_ROUNDS);
	if (unanswered.length)
		setTimeout(() => {
			for (const [k, n] of unanswered) names.set(k, n);
			timer ??= setTimeout(ask, 0);
		}, AGAIN_MS);
	timer = names.size || albums.size ? setTimeout(ask, GATHER_MS) : undefined;
}

// iTunes names its genres in English. The common ones have a name in the catalogs; any other is shown
// as it comes.
const LABELS: Record<string, TranslationKey> = {
	alternative: 'genres.alternative',
	blues: 'genres.blues',
	"children's music": 'genres.children',
	christian: 'genres.christian',
	'christian & gospel': 'genres.christian',
	classical: 'genres.classical',
	country: 'genres.country',
	dance: 'genres.dance',
	electronic: 'genres.electronic',
	gospel: 'genres.gospel',
	'hip-hop/rap': 'genres.hip_hop',
	holiday: 'genres.holiday',
	instrumental: 'genres.instrumental',
	jazz: 'genres.jazz',
	latin: 'genres.latin',
	metal: 'genres.metal',
	'new age': 'genres.new_age',
	pop: 'genres.pop',
	'pop latino': 'genres.latin_pop',
	'r&b/soul': 'genres.rnb',
	reggae: 'genres.reggae',
	rock: 'genres.rock',
	'singer/songwriter': 'genres.songwriter',
	soundtrack: 'genres.soundtrack',
	'urbano latino': 'genres.latin_urban',
	worldwide: 'genres.world',
	world: 'genres.world'
};
export function genreLabel(genre: string | undefined | null): string {
	if (!genre) return '';
	const key = LABELS[genre.toLowerCase()];
	return key ? t(key) : genre;
}
