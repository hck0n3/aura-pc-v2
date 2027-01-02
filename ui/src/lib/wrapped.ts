// "Your year in Aura" and "Your month": which stretch of time each covers, and which cards its
// numbers make. The rules are Aura for Android's (`WrappedBuilder.kt`), so both tell the same story.
// Pure: Rust counts (`wrapped.rs`), `wrappedview.ts` puts it in words, `wrapped.check.ts` pins it.
import type { Recap, SongItem, TopAlbum, TopArtist, TopSong } from './api';

/** Under either, the period says it has too little music instead of showing thin cards. */
export const MIN_PLAYS = 10;
export const MIN_MINUTES = 30;
/** Days into a new month, or year, in which the one that just ended is still the one shown. */
const EARLY_DAYS = 7;
/** Home offers the year through December and until this day of January. */
const HOME_UNTIL = 16;
const CARD_TOP = 5;

/** A year, or a month of it (0 = January). */
export interface Period {
	year: number;
	month?: number;
}
type Range = [since: number, until: number];

/** `2026` or `2026-12`, as the page's address has it. */
export function parsePeriod(arg: string): Period | null {
	const m = /^(\d{4})(?:-(0[1-9]|1[0-2]))?$/.exec(arg);
	return m ? { year: +m[1], month: m[2] ? +m[2] - 1 : undefined } : null;
}
export const periodArg = (p: Period) =>
	p.month === undefined ? `${p.year}` : `${p.year}-${String(p.month + 1).padStart(2, '0')}`;

export const yearNow = (now = new Date()): Period => ({
	year: now.getMonth() === 0 && now.getDate() <= EARLY_DAYS ? now.getFullYear() - 1 : now.getFullYear()
});
export function monthNow(now = new Date()): Period {
	const d = new Date(now.getFullYear(), now.getMonth() - (now.getDate() <= EARLY_DAYS ? 1 : 0), 1);
	return { year: d.getFullYear(), month: d.getMonth() };
}
/** The year Home offers today, or null out of season. */
export function homeYear(now = new Date()): number | null {
	if (now.getMonth() === 11) return now.getFullYear();
	return now.getMonth() === 0 && now.getDate() <= HOME_UNTIL ? now.getFullYear() - 1 : null;
}

export const previous = (p: Period): Period => {
	if (p.month === undefined) return { year: p.year - 1 };
	return p.month ? { year: p.year, month: p.month - 1 } : { year: p.year - 1, month: 11 };
};

const secs = (d: Date) => Math.floor(d.getTime() / 1000);
/** Unix secs, local midnights, the end left out. */
export function rangeOf(p: Period): Range {
	return p.month === undefined
		? [secs(new Date(p.year, 0, 1)), secs(new Date(p.year + 1, 0, 1))]
		: [secs(new Date(p.year, p.month, 1)), secs(new Date(p.year, p.month + 1, 1))];
}
export const running = (p: Period, now = new Date()) => {
	const [since, until] = rangeOf(p);
	return secs(now) >= since && secs(now) < until;
};

/** What a period is compared with: the whole one before it, or, while it still runs, the one before
 *  up to the same point, so ten days of December are never set against all of November. */
export function rangeBefore(p: Period, now = new Date()): Range {
	const [since, until] = rangeOf(previous(p));
	if (!running(p, now)) return [since, until];
	const back = new Date(now);
	if (p.month === undefined) back.setFullYear(back.getFullYear() - 1);
	else {
		// March 31 has no counterpart in February: its last day is.
		const last = new Date(p.year, p.month, 0).getDate();
		back.setDate(Math.min(back.getDate(), last));
		back.setMonth(back.getMonth() - 1);
	}
	return [since, Math.min(secs(back), until)];
}

export const hasEnough = (r: { secs: number; plays: number }) =>
	r.plays >= MIN_PLAYS && Math.floor(r.secs / 60) >= MIN_MINUTES;

/** Percent more (or less) than the period before at the same pace: 28 days weigh as 28. Null when
 *  that one had too little music, or the history began after it did. */
export function changeFrom(r: Recap, p: Period, now = new Date()): number | null {
	const [beforeSince, beforeUntil] = rangeBefore(p, now);
	const [heard, plays] = r.before;
	if (!hasEnough({ secs: heard, plays })) return null;
	const began = new Date((r.firstAt ?? 0) * 1000).setHours(0, 0, 0, 0) / 1000;
	if (began > beforeSince) return null;
	const [since, until] = rangeOf(p);
	const paced = (heard * (Math.min(secs(now), until) - since)) / (beforeUntil - beforeSince);
	return paced > 0 ? Math.trunc(((r.secs - paced) * 100) / paced) : null;
}

/** The day the history began, when that is inside the period but after its first day: the minutes
 *  are then "since" that day, not the whole of it. */
export function sinceOf(r: Recap, p: Period): number | null {
	const [since] = rangeOf(p);
	return r.firstAt !== null && r.firstAt >= since + 86_400 ? r.firstAt : null;
}

export type Personality =
	| 'night_owl'
	| 'early_bird'
	| 'loyal_fan'
	| 'explorer'
	| 'marathon'
	| 'all_rounder';

/** Seconds per hour of the day, every weekday together. */
export const byHour = (hours: number[]) =>
	Array.from({ length: 24 }, (_, h) =>
		Array.from({ length: 7 }, (_, d) => hours[d * 24 + h] ?? 0).reduce((a, b) => a + b, 0)
	);

/** Shares of the period, in whole percents, and minutes per day with music. */
export function traits(r: Recap) {
	const hour = byHour(r.hours);
	const share = (from: number[]) =>
		r.secs ? (from.reduce((sum, h) => sum + hour[h], 0) * 100) / r.secs : 0;
	return {
		night: share([22, 23, 0, 1, 2, 3, 4]),
		morning: share([5, 6, 7, 8]),
		topArtist: r.secs ? ((r.topArtists[0]?.secs ?? 0) * 100) / r.secs : 0,
		newArtists: r.artists ? (r.newArtists * 100) / r.artists : 0,
		perDay: r.days.length ? r.secs / 60 / r.days.length : 0
	};
}

/** The first of these that holds. */
export function personality(r: Recap): Personality {
	const x = traits(r);
	if (x.night >= 35) return 'night_owl';
	if (x.morning >= 25) return 'early_bird';
	if (x.topArtist >= 30) return 'loyal_fan';
	if (r.artists >= 10 && x.newArtists >= 40) return 'explorer';
	if (x.perDay >= 120) return 'marathon';
	return 'all_rounder';
}

/** The longest run of days in a row with music, inside the period. */
export function longestStreak(days: [string, number][]): number {
	let [best, run, last] = [0, 0, NaN];
	for (const [day] of days) {
		const [y, m, d] = day.split('-').map(Number);
		const n = Date.UTC(y, m - 1, d) / 864e5;
		run = n === last + 1 ? run + 1 : 1;
		best = Math.max(best, run);
		last = n;
	}
	return best;
}

/** The genre with the most listening among the top artists; `genres` is `api.artistGenres`'s answer,
 *  by artist name. Null while none of them has one: a genre is never guessed. */
export function topGenre(artists: TopArtist[], genres: Record<string, string>): string | null {
	const heard = new Map<string, number>();
	for (const a of artists) {
		const g = genres[a.name];
		if (g) heard.set(g, (heard.get(g) ?? 0) + a.secs);
	}
	let best: string | null = null;
	for (const [g, s] of heard) if (best === null || s > heard.get(best)!) best = g;
	return best;
}

export type Source = 'device' | 'cloud' | 'online';
/** Where the music came from, the biggest first, in percents that add up to 100. Empty unless two
 *  of the three hold 1% or more. */
export function sourceShares([device, cloud, online]: Recap['sources']): [Source, number][] {
	const all: [Source, number][] = [
		['device', device],
		['cloud', cloud],
		['online', online]
	];
	const total = device + cloud + online;
	const kept = all.filter(([, s]) => s > 0 && s * 100 >= total).sort((a, b) => b[1] - a[1]);
	if (kept.length < 2) return [];
	const sum = kept.reduce((n, [, s]) => n + s, 0);
	const exact = kept.map(([, s]) => (s * 100) / sum);
	const whole = exact.map(Math.floor);
	// The points rounding down lost go to whoever lost the most.
	const order = exact.map((_, i) => i).sort((a, b) => exact[b] - whole[b] - (exact[a] - whole[a]));
	const missing = 100 - whole.reduce((a, b) => a + b, 0);
	for (const i of order.slice(0, missing)) whole[i]++;
	return kept.map(([source], i) => [source, whole[i]]);
}

/** Seconds of each month of a year, or of each day of a month: the bars of the minutes card. */
export function timeline(p: Period, days: [string, number][]): number[] {
	const n = p.month === undefined ? 12 : new Date(p.year, p.month + 1, 0).getDate();
	const out = new Array<number>(n).fill(0);
	for (const [day, s] of days) {
		const [, m, d] = day.split('-').map(Number);
		out[(p.month === undefined ? m : d) - 1] += s;
	}
	return out;
}

export type Card =
	| { kind: 'intro' }
	| { kind: 'first_song'; song: SongItem; at: number }
	| { kind: 'minutes'; change: number | null; since: number | null }
	| { kind: 'weekday'; day: number; secs: number }
	| { kind: 'hour'; hour: number; secs: number }
	| { kind: 'artists'; top: TopArtist[] }
	| { kind: 'artist_share'; artist: TopArtist; percent: number }
	/** "Which one was it?": the three most played, in an order that gives nothing away. */
	| { kind: 'guess'; songs: SongItem[]; answer: string }
	| { kind: 'songs'; top: TopSong[] }
	| { kind: 'repeated'; song: TopSong }
	| { kind: 'albums'; top: TopAlbum[] }
	| { kind: 'day'; day: string; secs: number }
	| { kind: 'streak'; days: number }
	| { kind: 'new_artists'; count: number; first: TopArtist }
	| { kind: 'sources'; shares: [Source, number][] }
	| { kind: 'personality'; personality: Personality }
	| { kind: 'final'; personality: Personality };

/** What is open over the app, and the card it opens on. */
export interface Story {
	recap: Recap;
	period: Period;
	/** The period's genre in words, when it is known. */
	genre?: string;
	at?: Card['kind'];
}

/** The story, card by card, or null with too little music. Never an empty card. */
export function cardsOf(r: Recap, p: Period, now = new Date()): Card[] | null {
	if (!hasEnough(r)) return null;
	const top = (xs: number[]) => xs.indexOf(Math.max(...xs));
	const perDay = Array.from({ length: 7 }, (_, d) =>
		r.hours.slice(d * 24, d * 24 + 24).reduce((a, b) => a + b, 0)
	);
	const perHour = byHour(r.hours);
	const [day, hour] = [top(perDay), top(perHour)];
	const best = r.days.reduce<[string, number] | null>((b, d) => (b && b[1] >= d[1] ? b : d), null);
	const share = Math.min(100, Math.floor(traits(r).topArtist));
	const streak = longestStreak(r.days);
	const shares = sourceShares(r.sources);
	const who = personality(r);
	const cards: (Card | false | null | undefined)[] = [
		{ kind: 'intro' },
		r.firstSong && { kind: 'first_song', song: r.firstSong[0], at: r.firstSong[1] },
		{ kind: 'minutes', change: changeFrom(r, p, now), since: sinceOf(r, p) },
		perDay[day] > 0 && { kind: 'weekday', day, secs: perDay[day] },
		perHour[hour] > 0 && { kind: 'hour', hour, secs: perHour[hour] },
		r.topArtists.length > 0 && { kind: 'artists', top: r.topArtists.slice(0, CARD_TOP) },
		share >= 1 && { kind: 'artist_share', artist: r.topArtists[0], percent: share },
		r.topSongs.length > 2 && {
			kind: 'guess',
			songs: r.topSongs
				.slice(0, 3)
				.map((s) => s.song)
				.sort((a, b) => (a.video_id < b.video_id ? -1 : 1)),
			answer: r.topSongs[0].song.video_id
		},
		r.topSongs.length > 0 && { kind: 'songs', top: r.topSongs.slice(0, CARD_TOP) },
		r.topSongs[0]?.plays >= 2 && { kind: 'repeated', song: r.topSongs[0] },
		r.topAlbums.length > 0 && { kind: 'albums', top: r.topAlbums.slice(0, CARD_TOP) },
		best && { kind: 'day', day: best[0], secs: best[1] },
		streak >= 2 && { kind: 'streak', days: streak },
		r.topNewArtist && { kind: 'new_artists', count: r.newArtists, first: r.topNewArtist },
		shares.length > 0 && { kind: 'sources', shares },
		{ kind: 'personality', personality: who },
		{ kind: 'final', personality: who }
	];
	return cards.filter((c): c is Card => !!c);
}

/** By channel where the song links one, else by the whole credit: "Phoenix" is not "Phoenix Rising". */
function byArtist(s: SongItem, a: TopArtist): boolean {
	const linked = s.artist_runs?.filter((run) => run.id) ?? [];
	if (a.id && linked.length) return linked.some((run) => run.id === a.id);
	const name = a.name.toLowerCase();
	return (
		s.artists.toLowerCase() === name ||
		!!s.artist_runs?.some((run) => run.text.trim().toLowerCase() === name)
	);
}

/** The song that sounds under each card: that of the card's own number one, and under the ones
 *  about time a top song no earlier card has opened with. Undefined keeps what is playing, so the
 *  question never gives its answer away. `atHour`: what was played most at the listener's hour. */
export function soundsOf(cards: Card[], r: Recap, atHour?: SongItem): (SongItem | undefined)[] {
	const top = r.topSongs.map((s) => s.song);
	const used = new Set<string>();
	const fresh = () => top.find((s) => !used.has(s.video_id)) ?? top[0];
	return cards.map((c) => {
		if (c.kind === 'guess') return undefined;
		const song = (() => {
			switch (c.kind) {
				case 'intro':
				case 'songs':
				case 'final':
					return top[0];
				case 'first_song':
					return c.song;
				case 'repeated':
					return c.song.song;
				case 'hour':
					return atHour;
				case 'artists':
					return top.find((s) => byArtist(s, c.top[0]));
				case 'artist_share':
					return top.find((s) => !used.has(s.video_id) && byArtist(s, c.artist));
				case 'albums':
					return top.find((s) => s.album_id === c.top[0].id);
				case 'new_artists':
					return top.find((s) => byArtist(s, c.first));
			}
		})();
		const sound = song ?? fresh();
		if (sound) used.add(sound.video_id);
		return sound;
	});
}
