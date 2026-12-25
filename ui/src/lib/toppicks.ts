// "Destacados para ti": which cards the row holds and what a mood card plays. Pure, so
// `toppicks.check.ts` can pin it; `foryou.svelte.ts` does the fetching. The rules are Aura
// Android's (`AuraTopPicksSource.kt`), which took them from BitChord's Top Picks.
import type { ArtistPage, BrowseItem, SongItem } from './api';
import { dedupe, isBy, nameKey, type TasteArtist } from './homehero.ts';

export const MOODS = [
	'energy',
	'relax',
	'feeling_blue',
	'feel_good',
	'focus',
	'heartbreak',
	'love'
] as const;
export type Mood = (typeof MOODS)[number];

/** Top and bottom of a card of circles, and the small line on it. Artwork, not chrome: a card looks
 *  the same in every theme, like a cover does. */
export const PALETTES = [
	['#8F3F00', '#FF6A0F', '#FFC48A'],
	['#2D8A20', '#4FD22C', '#CBFFA3'],
	['#173E9E', '#2F7BFF', '#C0D8FF'],
	['#4A1E99', '#8A4BFF', '#DCC8FF'],
	['#0B6E6E', '#14B8A6', '#B5FFF3'],
	['#8E1426', '#F0364F', '#FFC4CC']
] as const;

interface Who {
	id: string;
	name: string;
}

/** What the row remembers for the day. The station and the song cards come from Quick picks live. */
export type Pick =
	| { type: 'release'; artist: Who; item: BrowseItem; year: string }
	| { type: 'station'; palette: number }
	| { type: 'mood'; mood: Mood }
	| { type: 'similar'; artist: Who; covers: string[]; palette: number }
	| { type: 'featured'; artist: Who; photo: string; audience?: string; songsId?: string }
	| { type: 'mix'; item: BrowseItem }
	| { type: 'discovery'; artist?: Who; item?: BrowseItem };

export type Rand = () => number;

export function shuffled<T>(list: readonly T[], rnd: Rand = Math.random): T[] {
	const out = [...list];
	for (let i = out.length - 1; i > 0; i--) {
		const j = Math.floor(rnd() * (i + 1));
		[out[i], out[j]] = [out[j], out[i]];
	}
	return out;
}

/** `count` of `ranked` at random, the higher one sits the likelier. */
export function weightedSample<T>(ranked: T[], count: number, rnd: Rand = Math.random): T[] {
	const pool = ranked.map((value, i) => ({ value, weight: ranked.length - i }));
	const picked: T[] = [];
	while (picked.length < count && pool.length) {
		let roll = rnd() * pool.reduce((sum, p) => sum + p.weight, 0);
		const at = pool.findIndex((p) => (roll -= p.weight) <= 0);
		picked.push(pool.splice(Math.max(at, 0), 1)[0].value);
	}
	return picked;
}

/** A mood for the hour: one that suits it seven times in ten, any of them the rest. */
export function moodFor(hour: number, rnd: Rand = Math.random): Mood {
	const suited: Mood[] =
		hour >= 5 && hour <= 8
			? ['energy', 'feel_good', 'focus']
			: hour >= 9 && hour <= 11
				? ['focus', 'feel_good', 'energy']
				: hour >= 12 && hour <= 16
					? ['feel_good', 'focus', 'energy', 'relax']
					: hour >= 17 && hour <= 19
						? ['energy', 'feel_good', 'relax']
						: hour >= 20 && hour <= 22
							? ['love', 'relax', 'heartbreak', 'feel_good']
							: ['relax', 'feeling_blue', 'heartbreak', 'love'];
	const from = rnd() < 0.7 ? suited : MOODS;
	return from[Math.floor(rnd() * from.length)];
}

/** An artist page's photo: the round avatar where there is one, else the wide header. */
export const photoOf = (page: ArtistPage): string | undefined =>
	page.avatar || page.thumbnail || undefined;

/** The artist's own photo, then two of "Fans might also like", which is the shelf of artists only. */
function similarCovers(artist: Who, page: ArtistPage): string[] {
	const photo = photoOf(page);
	if (!photo) return [];
	const own = nameKey(artist.name);
	const seen = new Set([photo]);
	const related = page.sections.find(
		(s) => s.items.length > 0 && s.items.every((i) => i.kind === 'artist')
	);
	const covers = (related?.items ?? [])
		.filter((i) => i.id !== artist.id && nameKey(i.title) !== own)
		.flatMap((i) => (i.thumbnail && !seen.has(i.thumbnail) && seen.add(i.thumbnail) ? [i.thumbnail] : []))
		.slice(0, 2);
	return [photo, ...covers];
}

/** Their newest album or single, when it came out in `year`. A page lists each shelf newest first. */
export function releaseOf(artist: Who, page: ArtistPage, year: number): Pick | null {
	for (const section of page.sections) {
		const item = section.items[0];
		// Not a guest shelf ("Featured on"), whose cards name somebody else, nor a playlist.
		if (item?.kind !== 'album') continue;
		if (new RegExp(`\\b${year}\\b`).test(item.subtitle ?? ''))
			return { type: 'release', artist, item, year: String(year) };
	}
	return null;
}

type Mix = 'discover' | 'new_release';
/** The account's own mixes, told apart by title as on Android, plus Spanish. */
export function findMixes(items: BrowseItem[]): Partial<Record<Mix, BrowseItem>> {
	const found: Partial<Record<Mix, BrowseItem>> = {};
	for (const item of items) {
		if (item.kind !== 'playlist' || !item.id.replace(/^VL/, '').startsWith('RDTMAK')) continue;
		const title = item.title.toLowerCase();
		const mix: Mix | null = /discover|descubr/.test(title)
			? 'discover'
			: /new release|novedades|lanzamientos/.test(title)
				? 'new_release'
				: null;
		if (mix) found[mix] ??= item;
	}
	return found;
}

/**
 * The day's row: a new release first when there is one, the rest shuffled. `artists` are the three
 * drawn for today with the pages that answered; `releases` may come from further down the chart.
 */
export function buildPicks(
	input: {
		artists: { artist: Who; page: ArtistPage }[];
		release: Pick | null;
		mixes: Partial<Record<Mix, BrowseItem>>;
		hour: number;
	},
	rnd: Rand = Math.random
): Pick[] {
	const palettes = shuffled(
		PALETTES.map((_, i) => i),
		rnd
	);
	const picks: Pick[] = [
		{ type: 'station', palette: palettes[0] },
		{ type: 'mood', mood: moodFor(input.hour, rnd) }
	];
	const similar = (at: number, palette: number) => {
		const it = input.artists[at];
		const covers = it ? similarCovers(it.artist, it.page) : [];
		if (covers.length) picks.push({ type: 'similar', artist: it.artist, covers, palette });
	};
	similar(0, palettes[1]);
	const second = input.artists[1];
	const photo = second && photoOf(second.page);
	if (second && photo)
		picks.push({
			type: 'featured',
			artist: second.artist,
			photo,
			audience: second.page.monthlyListeners || second.page.subscribers || undefined,
			songsId: second.page.topSongsId
		});
	if (input.mixes.new_release) picks.push({ type: 'mix', item: input.mixes.new_release });
	similar(2, palettes[2]);
	if (input.mixes.discover) picks.push({ type: 'discovery', item: input.mixes.discover });
	else if (input.artists[0]) picks.push({ type: 'discovery', artist: input.artists[0].artist });
	const rest = shuffled(picks, rnd);
	return input.release ? [input.release, ...rest] : rest;
}

// --- what a mood card plays -----------------------------------------------------------------------

/** YouTube's Moods & Genres category for each mood. Heartbreak and Feeling blue share "Sad" and part
 *  ways on the shelf's title. Read off the live page 2026-12-24. */
export const MOOD_PARAMS: Record<Mood, string> = {
	energy: 'ggMPOg1uX2lRZUZiMnNrQnJW',
	relax: 'ggMPOg1uX1JOQWZFeDByc2Jm',
	feeling_blue: 'ggMPOg1uX3NISTh4UmtWcFgz',
	feel_good: 'ggMPOg1uXzZQbDB5eThLRTQ3',
	focus: 'ggMPOg1uX0NvNGNhWThMYWRh',
	heartbreak: 'ggMPOg1uX3NISTh4UmtWcFgz',
	love: 'ggMPOg1uX1JCQnB2QXVYVEIz'
};

const SHELF_WORDS: Partial<Record<Mood, string[]>> = {
	relax: ['unwind', 'peaceful', 'relaxing', 'laidback', 'relaj', 'tranquil', 'calma'],
	feeling_blue: ['sad', 'melanchol', 'lonely', 'trist', 'melanc'],
	heartbreak: ['heartbreak', 'breakup', 'break-up', 'broken', 'heartache', 'desamor', 'ruptura', 'corazón roto']
};

/** Words that steer a mood toward the listener's own scene. `locale` as the system gives it. */
export function regionHints(locale: string): string[] {
	const [lang, ...rest] = locale.split(/[-_]/);
	const country = rest.at(-1)?.toUpperCase();
	if (country === 'IN') return ['bollywood', 'indian', 'hindi', 'punjabi', 'desi'];
	if (country === 'PK') return ['pakistani', 'urdu', 'punjabi'];
	if (country === 'BR') return ['brazil', 'sertanejo', 'funk'];
	if (lang === 'ko') return ['k-pop', 'korean'];
	if (lang === 'ja') return ['j-pop', 'japanese'];
	if (lang === 'es') return ['latin', 'reggaeton', 'reguet', 'español'];
	return [];
}

interface Shelf {
	title: string;
	items: BrowseItem[];
}

const MOOD_PLAYLISTS = 3;
const MOOD_QUEUE = 60;

/** Three playlists off the shelf that fits the mood and the listener best. */
export function moodPlaylists(
	mood: Mood,
	shelves: Shelf[],
	hints: string[],
	rnd: Rand = Math.random
): BrowseItem[] {
	return shelfPlaylists(SHELF_WORDS[mood] ?? [], shelves, hints, rnd);
}

/** The same with the words its title should have, which count more than the listener's `hints`. */
export function shelfPlaylists(
	words: string[],
	shelves: Shelf[],
	hints: string[],
	rnd: Rand = Math.random
): BrowseItem[] {
	const scored = shelves.flatMap((s) => {
		const items = s.items.filter((i) => i.kind === 'playlist');
		if (!items.length) return [];
		const title = s.title.toLowerCase();
		const hits = (list: string[]) => list.filter((w) => title.includes(w)).length;
		return [{ items, score: 2 * hits(words) + hits(hints) }];
	});
	if (!scored.length) return [];
	const best = Math.max(...scored.map((s) => s.score));
	const fits = scored.filter((s) => s.score === best);
	const shelf = fits[Math.floor(rnd() * fits.length)];
	return shuffled(shelf.items.slice(0, 6), rnd).slice(0, MOOD_PLAYLISTS);
}

/**
 * The songs of a mood in the order they play: the artists this listener plays come first, one song
 * in five is anybody's, and no artist follows themselves while there is somebody else to play.
 */
export function moodQueue(
	songs: SongItem[],
	taste: TasteArtist[],
	rnd: Rand = Math.random
): SongItem[] {
	const affinity = (s: SongItem) => taste.find((a) => isBy(s, a))?.plays ?? 0;
	const pool = shuffled(dedupe(songs), rnd).map((song) => ({ song, score: affinity(song) }));
	pool.sort((a, b) => b.score - a.score);
	const out: SongItem[] = [];
	let last = '';
	while (pool.length && out.length < MOOD_QUEUE) {
		const from = out.length % 5 === 4 ? Math.floor(rnd() * pool.length) : 0;
		const lead = (s: SongItem) => nameKey(s.artist_runs?.[0]?.text ?? s.artists);
		let at = pool.findIndex((p, i) => i >= from && lead(p.song) !== last);
		if (at < 0) at = 0;
		const [{ song }] = pool.splice(at, 1);
		last = lead(song);
		out.push(song);
	}
	return out;
}
