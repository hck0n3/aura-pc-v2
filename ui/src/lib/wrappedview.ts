// The recap's cards in words: what each one shows, once, for the screen (`WrappedStory.svelte`) and
// for the picture to share (`wrappedimage.ts`) alike.
import type { IconSvgElement } from '@hugeicons/svelte';
import {
	CompassIcon,
	FavouriteIcon,
	FireIcon,
	HeadphonesIcon,
	Moon02Icon,
	Sun03Icon
} from '@hugeicons/core-free-icons';
import type { Recap } from './api';
import { t, type TranslationKey } from './i18n.svelte';
import { listened } from './stats';
import {
	byHour,
	running,
	periodArg,
	previous,
	timeline,
	traits,
	type Card,
	type Period,
	type Personality
} from './wrapped';

export interface Bar {
	/** Its height, 0 to 1. */
	at: number;
	label?: string;
	/** The one the card is about. */
	top: boolean;
}
export interface CardView {
	kind: Card['kind'];
	kicker: string;
	/** The one thing the card says. */
	big?: string;
	lines: string[];
	/** Said in the story only: a picture has nothing to click. */
	hint?: string;
	stats?: { value: string; label: string }[];
	/** `share`: its listening against the first one's, 0 to 1. */
	list?: { title: string; detail: string; cover?: string | null; share?: number }[];
	/** The last card: what the whole period comes down to. */
	rows?: { label: string; value: string }[];
	cover?: string | null;
	covers?: (string | null | undefined)[];
	/** An artist's picture. */
	round?: boolean;
	bars?: Bar[];
	/** Part of the whole, 0 to 1. */
	ring?: number;
	/** A leaf of the calendar. */
	leaf?: { month: string; day: string; weekday: string };
	/** Days in a row. */
	run?: number;
	/** The emblem of a personality. */
	icon?: IconSvgElement;
}

/** `2026`, or `December 2026`. */
export const periodName = (p: Period, tag: string) =>
	p.month === undefined
		? String(p.year)
		: new Intl.DateTimeFormat(tag, { month: 'long', year: 'numeric' }).format(
				new Date(p.year, p.month, 1)
			);

export const periodTitle = (p: Period) =>
	p.month === undefined ? t('wrapped.year_title') : t('wrapped.month_title');

export const EMBLEMS: Record<Personality, IconSvgElement> = {
	night_owl: Moon02Icon,
	early_bird: Sun03Icon,
	loyal_fan: FavouriteIcon,
	explorer: CompassIcon,
	marathon: FireIcon,
	all_rounder: HeadphonesIcon
};

const monthLetter = (m: number, tag: string) =>
	new Intl.DateTimeFormat(tag, { month: 'narrow' }).format(new Date(2026, m, 1));
/** The 1st, the 5th, the 10th… of a month's bars: thirty numbers don't fit under them. */
const dayLabel = (i: number) => (!i || (i + 1) % 5 === 0 ? String(i + 1) : '');

function barsOf(values: number[], label: (i: number) => string): Bar[] {
	const most = Math.max(...values, 1);
	const top = values.indexOf(most);
	return values.map((v, i) => ({ at: v / most, label: label(i), top: i === top }));
}
/** The period's minutes as bars: a year's months, a month's days. */
export const minuteBars = (r: Recap, p: Period, tag: string): Bar[] =>
	barsOf(timeline(p, r.days), (i) => (p.month === undefined ? monthLetter(i, tag) : dayLabel(i)));

/** `photos`: artist id to their photo, for the ones that have loaded. */
export function viewOf(
	card: Card,
	r: Recap,
	p: Period,
	tag: string,
	photos: Record<string, string>,
	/** The period's genre in words, when it is known. */
	genre?: string
): CardView {
	return { kind: card.kind, ...inWords() };

	function inWords(): Omit<CardView, 'kind'> {
		const num = new Intl.NumberFormat(tag);
		const percent = (n: number) =>
			new Intl.NumberFormat(tag, { style: 'percent' }).format(Math.floor(n) / 100);
		const date = (o: Intl.DateTimeFormatOptions, d: Date) =>
			new Intl.DateTimeFormat(tag, o).format(d);
		const minutes = Math.floor(r.secs / 60);
		const photo = (a: { id: string | null; thumbnail: string | null }) =>
			(a.id && photos[a.id]) || a.thumbnail;
		const plays = (n: number) => t('library.play_count', { count: num.format(n) });

		switch (card.kind) {
			case 'intro':
				return {
					kicker: periodTitle(p),
					big: periodName(p, tag),
					lines: [],
					hint: t('wrapped.intro'),
					covers: r.topSongs.slice(0, 9).map((x) => x.song.thumbnail)
				};
			case 'first_song':
				return {
					kicker: t(p.month === undefined ? 'wrapped.first_song_year' : 'wrapped.first_song_month'),
					big: card.song.title,
					lines: [
						card.song.artists,
						date({ dateStyle: 'long', timeStyle: 'short' }, new Date(card.at * 1000))
					],
					cover: card.song.thumbnail
				};
			case 'minutes': {
				const before = periodName(previous(p), tag);
				const line = (n: number) => {
					const key = n > 0 ? 'more' : n < 0 ? 'less' : 'same';
					return t(running(p) ? `wrapped.${key}_so_far` : `wrapped.${key}`, {
						percent: percent(Math.abs(n)),
						before
					});
				};
				return {
					kicker: t('wrapped.minutes_title'),
					big: t('wrapped.minutes', { count: num.format(minutes) }),
					lines: [
						...(card.since
							? [
									t('wrapped.since', {
										date: date({ dateStyle: 'long' }, new Date(card.since * 1000))
									})
								]
							: []),
						...(card.change === null ? [] : [line(card.change)])
					],
					stats: [
						{ value: num.format(r.plays), label: t('stats.plays') },
						{ value: num.format(r.days.length), label: t('wrapped.days') },
						{ value: num.format(r.songs), label: t('common.songs') },
						{ value: num.format(r.artists), label: t('common.artists') }
					],
					bars: minuteBars(r, p, tag)
				};
			}
			case 'weekday':
				return {
					kicker: t('wrapped.weekday_title'),
					big: date({ weekday: 'long' }, new Date(2026, 0, 4 + card.day)),
					lines: [t('wrapped.weekday_line', { time: listened(card.secs, tag) })],
					bars: barsOf(
						Array.from({ length: 7 }, (_, d) =>
							r.hours.slice(d * 24, d * 24 + 24).reduce((a, b) => a + b, 0)
						),
						(d) => date({ weekday: 'short' }, new Date(2026, 0, 4 + d))
					)
				};
			case 'hour':
				return {
					kicker: t('wrapped.hour_title'),
					big: date({ hour: 'numeric', minute: '2-digit' }, new Date(2026, 0, 4, card.hour)),
					lines: [t('wrapped.hour_line', { time: listened(card.secs, tag) })],
					bars: barsOf(byHour(r.hours), (h) => (h % 6 ? '' : date({ hour: 'numeric' }, new Date(2026, 0, 4, h))))
				};
			case 'artists':
				return {
					kicker: t('stats.top_artists'),
					lines: [],
					round: true,
					list: card.top.map((a) => ({
						title: a.name,
						detail: listened(a.secs, tag),
						cover: photo(a),
						share: a.secs / (card.top[0].secs || 1)
					}))
				};
			case 'artist_share':
				return {
					kicker: t('wrapped.number_one'),
					big: card.artist.name,
					lines: [t('wrapped.artist_share', { percent: percent(card.percent) })],
					ring: card.percent / 100,
					cover: photo(card.artist),
					round: true
				};
			case 'songs':
				return {
					kicker: t('stats.top_songs'),
					lines: [],
					list: card.top.map((s) => ({
						title: s.song.title,
						detail: `${s.song.artists} · ${plays(s.plays)}`,
						cover: s.song.thumbnail,
						share: s.plays / card.top[0].plays
					}))
				};
			case 'guess':
				return { kicker: t('recap.guess_kicker'), big: t('recap.guess_title'), lines: [] };
			case 'repeated':
				return {
					kicker: t('wrapped.repeated_title'),
					big: card.song.song.title,
					lines: [
						card.song.song.artists,
						t('wrapped.times', { count: num.format(card.song.plays) })
					],
					cover: card.song.song.thumbnail
				};
			case 'albums':
				return {
					kicker: t('stats.top_albums'),
					lines: [],
					list: card.top.map((a) => ({
						title: a.title,
						detail: [a.artist, listened(a.secs, tag)].filter(Boolean).join(' · '),
						cover: a.thumbnail
					}))
				};
			case 'day':
				return {
					kicker: t('wrapped.day_title'),
					big: date({ weekday: 'long', day: 'numeric', month: 'long' }, new Date(`${card.day}T00:00`)),
					lines: [t('wrapped.of_music', { time: listened(card.secs, tag) })],
					leaf: {
						month: date({ month: 'long' }, new Date(`${card.day}T00:00`)),
						day: date({ day: 'numeric' }, new Date(`${card.day}T00:00`)),
						weekday: date({ weekday: 'long' }, new Date(`${card.day}T00:00`))
					}
				};
			case 'streak':
				return {
					kicker: t('wrapped.streak_title'),
					big: t('wrapped.streak', { count: num.format(card.days) }),
					lines: [t('wrapped.streak_line')],
					run: card.days
				};
			case 'new_artists':
				return {
					kicker: t('wrapped.new_artists_title'),
					big: num.format(card.count),
					lines: [t('wrapped.new_artists_line', { name: card.first.name })],
					cover: photo(card.first),
					round: true
				};
			case 'sources':
				return {
					kicker: t('wrapped.sources_title'),
					lines: [t(`wrapped.source_${card.shares[0][0]}`)],
					big: percent(card.shares[0][1]),
					bars: card.shares.map(([source, n], i) => ({
						at: n / 100,
						label: `${t(`wrapped.source_${source}`)} · ${percent(n)}`,
						top: !i
					}))
				};
			case 'personality': {
				const x = traits(r);
				const name = r.topArtists[0]?.name ?? '';
				const facts = {
					night: x.night >= 1 && t('wrapped.fact_night', { percent: percent(x.night) }),
					morning: x.morning >= 1 && t('wrapped.fact_morning', { percent: percent(x.morning) }),
					artist: x.topArtist >= 1 && t('wrapped.fact_artist', { percent: percent(x.topArtist), name }),
					fresh: x.newArtists >= 1 && t('wrapped.fact_new', { percent: percent(x.newArtists) }),
					day: x.perDay >= 1 && t('wrapped.fact_day', { time: listened(x.perDay * 60, tag) })
				};
				// The fact that decided it first.
				const order: Record<typeof card.personality, (keyof typeof facts)[]> = {
					night_owl: ['night', 'day', 'artist'],
					early_bird: ['morning', 'day', 'artist'],
					loyal_fan: ['artist', 'day', 'fresh'],
					explorer: ['fresh', 'artist', 'day'],
					marathon: ['day', 'artist', 'night'],
					all_rounder: ['day', 'artist', 'fresh']
				};
				return {
					kicker: t('wrapped.personality_title'),
					icon: EMBLEMS[card.personality],
					big: t(`wrapped.personality.${card.personality}`),
					lines: [
						t(`wrapped.personality_line.${card.personality}`),
						...order[card.personality].map((k) => facts[k]).filter((f) => !!f)
					] as string[]
				};
			}
			case 'final': {
				const rows: [string, string | undefined][] = [
					['minutes', num.format(minutes)],
					['artist', r.topArtists[0]?.name],
					['song', r.topSongs[0]?.song.title],
					['genre', genre],
					['personality', t(`wrapped.personality.${card.personality}`)]
				];
				return {
					kicker: periodTitle(p),
					big: periodName(p, tag),
					lines: [],
					cover: r.topArtists[0] ? photo(r.topArtists[0]) : r.topSongs[0]?.song.thumbnail,
					rows: rows.flatMap(([k, value]) =>
						value ? [{ label: t(`wrapped.row_${k}` as TranslationKey), value }] : []
					)
				};
			}
		}
	}
}

/** Days in a row as squares: weeks, or a block of its own while they are fewer than one. */
export const runColumns = (days: number) => (days < 7 ? Math.ceil(Math.sqrt(days)) : 7);

/** What the picture is saved as: `Aura 2026-12 3.png`. */
export const imageName = (p: Period, index: number) => `Aura ${periodArg(p)} ${index + 1}.png`;
