// What Home knows about the listener today: the artist that heads "Tu sonido de hoy" and the cards of
// "Destacados para ti". Both are drawn once a day and kept for the rest of it, so coming back to Home
// finds the same page. The choosing itself is pure and lives in `homehero.ts` and `toppicks.ts`.
//
// Nothing here can fail the page: whatever does not answer leaves its card or its photo out.
import * as api from './api';
import type { BrowseItem, HomeSection, SongItem } from './api';
import { artistPage, asSong, playItem } from './browse';
import { dayKey, dayLead, dayQueue, dedupe, epochDay, fromToday, type TasteArtist } from './homehero';
import { auth, openPlayer, playback, toast } from './player.svelte';
import {
	MOOD_PARAMS,
	buildPicks,
	findMixes,
	moodPlaylists,
	moodQueue,
	photoOf,
	regionHints,
	releaseOf,
	shuffled,
	weightedSample,
	type Mood,
	type Pick
} from './toppicks';
import { hiddenArtist, seen } from './hidden.svelte';
import { t } from './i18n.svelte';

export interface Hero {
	artist: { id: string; name: string };
	/** Wide photo from the artist's page. */
	photo: string;
	/** Up to three round photos, the day's artist first. */
	faces: string[];
}

export const forYou = $state({
	/** The songs of the feed's Quick picks shelf. */
	quick: [] as SongItem[],
	taste: [] as TasteArtist[],
	hero: null as Hero | null,
	/** False until today's artist is known, or known not to exist. */
	heroReady: false,
	picks: [] as Pick[],
	/** The card whose songs are being fetched. */
	starting: null as string | null
});

/** The three of them without what is hidden since they were drawn. */
export const quickPicks = (): SongItem[] => seen(forYou.quick);
export const todayHero = (): Hero | null => {
	const { hero } = forYou;
	return hero && !hiddenArtist(hero.artist.id, hero.artist.name) ? hero : null;
};
const allowed = (p: Pick): boolean =>
	!('artist' in p && p.artist && hiddenArtist(p.artist.id, p.artist.name)) &&
	!('item' in p && p.item && !seen([p.item]).length);
export const topPicks = (): Pick[] => forYou.picks.filter(allowed);

const HERO_KEY = 'home_hero';
const PICKS_KEY = 'home_top_picks';
const RETRY_MINUTES = [1, 5, 15];
/** A tap gives up after this long. */
const TAP_MS = 15_000;

/** Kept per day and per account: the mixes in the row belong to whoever is signed in. */
const stamp = () => `${dayKey()}:${auth.account?.channelId ?? ''}`;
function recall<T>(key: string): T | null {
	try {
		const saved = JSON.parse(localStorage.getItem(key) ?? 'null');
		return saved?.stamp === stamp() ? (saved.value as T) : null;
	} catch {
		return null;
	}
}
const remember = (key: string, value: unknown) =>
	localStorage.setItem(key, JSON.stringify({ stamp: stamp(), value }));

/** The feed as it grows. Quick picks and the account's mixes can come a page or two in. */
export function noteFeed(sections: HomeSection[]): void {
	const quick = sections.find((s) => s.kind === 'quick_picks');
	const found = (quick?.items ?? []).filter((i) => i.kind === 'song');
	const ids = found.map((i) => i.id).join();
	if (found.length && ids !== quickFrom) {
		quickFrom = ids;
		// In the listener's own order; as YouTube sent them if that can't be had.
		api
			.homeRanked(found)
			.catch(() => found)
			.then((ranked) => {
				if (quickFrom === ids) forYou.quick = dedupe((ranked.length ? ranked : found).map(asSong));
			});
	}
	mixes = findMixes(sections.flatMap((s) => s.items));
}
/** The shelf `forYou.quick` was made from, so a growing feed doesn't shuffle it again. */
let quickFrom = '';
let mixes: ReturnType<typeof findMixes> = {};

async function loadHero(): Promise<void> {
	const kept = recall<Hero>(HERO_KEY);
	if (kept && !hiddenArtist(kept.artist.id, kept.artist.name)) {
		forYou.hero = kept;
		return;
	}
	const faces: string[] = [];
	let hero: Hero | null = null;
	for (const { id, name } of fromToday(forYou.taste, epochDay())) {
		const page = await artistPage(id);
		const face = page && photoOf(page);
		if (!page?.thumbnail || !face) continue;
		hero ??= { artist: { id, name }, photo: page.thumbnail, faces };
		faces.push(face);
		if (faces.length === 3) break;
	}
	forYou.hero = hero;
	if (hero) remember(HERO_KEY, hero);
}

/** Whether today's row is complete enough to keep. */
async function loadPicks(): Promise<boolean> {
	const kept = recall<Pick[]>(PICKS_KEY);
	if (kept?.length && kept.every(allowed)) {
		forYou.picks = kept;
		return true;
	}
	const drawn = weightedSample(forYou.taste, 3);
	const year = new Date().getFullYear();
	const artists = (
		await Promise.all(drawn.map(async (artist) => ({ artist, page: await artistPage(artist.id) })))
	).flatMap(({ artist: { id, name }, page }) => (page ? [{ artist: { id, name }, page }] : []));
	// The drawn three first: their pages are already here. Then the top of the chart, one at a time.
	let release: Pick | null = null;
	for (const { id, name } of [...drawn, ...forYou.taste.slice(0, 5)]) {
		const page = await artistPage(id);
		release = page && releaseOf({ id, name }, page, year);
		if (release) break;
	}
	forYou.picks = buildPicks({ artists, release, mixes, hour: new Date().getHours() });
	const whole = !forYou.taste.length || artists.length > 0;
	if (artists.length) remember(PICKS_KEY, forYou.picks);
	return whole;
}

let run = 0;
let retry: ReturnType<typeof setTimeout> | undefined;

/** Read the day's artist and row. Safe to call on every visit: a day already drawn is only read back.
 *  Returns what stops its retries. */
export function loadForYou(): () => void {
	const mine = ++run;
	clearTimeout(retry);
	const attempt = async (tries: number) => {
		const taste = await api.homeTaste().catch(() => [] as TasteArtist[]);
		if (mine !== run) return;
		forYou.taste = taste;
		await loadHero();
		forYou.heroReady = true;
		const done = await loadPicks();
		if (mine === run && (!done || (taste.length && !forYou.hero)) && tries < RETRY_MINUTES.length)
			retry = setTimeout(() => attempt(tries + 1), RETRY_MINUTES[tries] * 60_000);
	};
	attempt(0);
	return () => {
		// A sign-in remounts Home, and the new page starts before the old one stops: only the latest
		// run may be ended, or the page on screen would lose its row.
		if (mine !== run) return;
		run++;
		clearTimeout(retry);
	};
}

// --- playing --------------------------------------------------------------------------------------

const todayArtist = (): TasteArtist | null => {
	const hero = todayHero();
	return (hero && forYou.taste.find((a) => a.id === hero.artist.id)) ?? null;
};

/** What may move behind today's photo. */
function todayMotion(): Omit<api.DayMotion, 'titles'> {
	const hero = todayHero();
	const artist = todayArtist();
	// The photo of somebody whose plays are gone: there is no telling whose the first song is.
	const song = hero && !artist ? undefined : dayLead(artist, quickPicks());
	return {
		channel: hero?.artist.id,
		artist: hero?.artist.name ?? '',
		lead: song && { title: song.title, artists: song.artists, album: song.album }
	};
}

/** Says when that loop has to be looked for again: another photo, or a song where there was none. A
 *  new first song by the same artist is not a reason, or the picture would restart as they listen. */
export function todayMotionKey(): string | undefined {
	if (!forYou.heroReady) return;
	const { channel, lead } = todayMotion();
	if (channel) return `${channel} ${!!lead}`;
	return lead && `${lead.title} ${lead.artists}`;
}

/** The loop itself, once Quick picks have had a moment to land. */
export async function loadTodayMotion(key: string): Promise<ArrayBuffer> {
	await new Promise((done) => setTimeout(done, 1500));
	if (todayMotionKey() !== key) return new ArrayBuffer(0);
	const day = todayMotion();
	// Without their page the artist can't be told from a namesake; the song's album still can.
	const page = day.channel ? await artistPage(day.channel).catch(() => null) : null;
	const items = page?.sections.flatMap((s) => s.items) ?? [];
	const titles = [
		...(page?.topSongs ?? []).map((s) => s.title),
		...items.filter((i) => i.kind === 'song' || i.kind === 'album').map((i) => i.title)
	];
	return api.animatedDay({ ...day, titles });
}

export function playToday(): void {
	const queue = dayQueue(todayArtist(), quickPicks());
	if (queue.length) start(queue, t('home.today_title'));
}

export const playQuickPicks = () => start(quickPicks(), t('home.kinds.quick_picks'));

function start(songs: SongItem[], title: string): void {
	openPlayer();
	api.playPlaylist(songs, 0, undefined, title).catch((e) => toast.error(String(e)));
}

let tap = 0;

/**
 * Fetch a card's songs and play them. The newest tap wins, and one whose songs arrive after
 * something else started playing is dropped: nobody wants a click from ten seconds ago to take over.
 */
async function startWhenReady(id: string, title: string, fetch: () => Promise<SongItem[]>) {
	const mine = ++tap;
	const before = playback.now?.videoId;
	forYou.starting = id;
	let timer: ReturnType<typeof setTimeout> | undefined;
	try {
		const late = new Promise<never>((_, reject) => (timer = setTimeout(reject, TAP_MS)));
		const songs = await Promise.race([fetch(), late]);
		if (mine !== tap || playback.now?.videoId !== before) return;
		if (songs.length) start(songs, title);
		else toast.error(t('toasts.could_not_play'));
	} catch {
		if (mine === tap) toast.error(t('toasts.could_not_play'));
	} finally {
		clearTimeout(timer);
		if (mine === tap) forYou.starting = null;
	}
}

async function moodSongs(mood: Mood): Promise<SongItem[]> {
	const shelves = await api.getMoodShelves(MOOD_PARAMS[mood]);
	const lists = await Promise.all(
		moodPlaylists(mood, shelves, regionHints(navigator.language)).map((p) =>
			api.getPlaylist(p.id).then(
				(page) => page.items,
				() => [] as SongItem[]
			)
		)
	);
	return moodQueue(lists.flat(), forYou.taste);
}

const songsOf = async (item: BrowseItem) => (await api.getPlaylist(item.id)).items;

/** `title` is the card's, for the queue's "Next from". */
export function playPick(pick: Pick, title: string): void {
	const id = pickId(pick);
	switch (pick.type) {
		case 'station':
			return void playQuickPicks();
		case 'release':
			forYou.starting = id;
			return void playItem(pick.item).finally(() => {
				if (forYou.starting === id) forYou.starting = null;
			});
		case 'mood':
			return void startWhenReady(id, title, () => moodSongs(pick.mood));
		case 'similar':
			return void startWhenReady(id, title, () => api.artistRadio(pick.artist.id));
		case 'featured':
			return void startWhenReady(id, title, async () => {
				const songs = pick.songsId
					? (await api.getPlaylist(pick.songsId)).items
					: ((await artistPage(pick.artist.id))?.topSongs ?? []);
				return shuffled(songs);
			});
		case 'mix':
			return void startWhenReady(id, title, () => songsOf(pick.item));
		case 'discovery':
			return void startWhenReady(id, title, () =>
				pick.item ? songsOf(pick.item) : api.discoveryStation(pick.artist!.id)
			);
	}
}

/** One key per card. */
export const pickId = (p: Pick): string =>
	p.type === 'similar' || p.type === 'featured' ? `${p.type}:${p.artist.id}` : p.type;
