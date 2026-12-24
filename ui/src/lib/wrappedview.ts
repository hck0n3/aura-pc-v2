// The recap's cards in words: what each one shows, once, for the screen (`WrappedStory.svelte`) and
// for the picture to share (`wrappedimage.ts`) alike.
import type { Recap } from './api';
import { t } from './i18n.svelte';
import { listened } from './stats';
import { running, periodArg, previous, timeline, traits, type Card, type Period } from './wrapped';

export interface CardView {
	kicker: string;
	/** The one thing the card says. */
	big?: string;
	lines: string[];
	/** Said in the story only: a picture has nothing to click. */
	hint?: string;
	stats?: { value: string; label: string }[];
	list?: { title: string; detail: string; cover?: string | null }[];
	cover?: string | null;
	/** An artist's picture is a circle, a cover is a square. */
	round?: boolean;
	/** Heights, 0 to 1. */
	bars?: number[];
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

/** `photos`: artist id to their photo, for the ones that have loaded. */
export function viewOf(
	card: Card,
	r: Recap,
	p: Period,
	tag: string,
	photos: Record<string, string>
): CardView {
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
				cover: r.topSongs[0]?.song.thumbnail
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
			const bars = timeline(p, r.days);
			const most = Math.max(...bars, 1);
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
				bars: bars.map((s) => s / most)
			};
		}
		case 'weekday':
			return {
				kicker: t('wrapped.weekday_title'),
				big: date({ weekday: 'long' }, new Date(2026, 0, 4 + card.day)),
				lines: [t('wrapped.weekday_line', { time: listened(card.secs, tag) })]
			};
		case 'hour':
			return {
				kicker: t('wrapped.hour_title'),
				big: date({ hour: 'numeric', minute: '2-digit' }, new Date(2026, 0, 4, card.hour)),
				lines: [t('wrapped.hour_line', { time: listened(card.secs, tag) })]
			};
		case 'artists':
			return {
				kicker: t('stats.top_artists'),
				lines: [],
				round: true,
				list: card.top.map((a) => ({
					title: a.name,
					detail: listened(a.secs, tag),
					cover: photo(a)
				}))
			};
		case 'artist_share':
			return {
				kicker: t('wrapped.number_one'),
				big: card.artist.name,
				lines: [t('wrapped.artist_share', { percent: percent(card.percent) })],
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
					cover: s.song.thumbnail
				}))
			};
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
				lines: [t('wrapped.of_music', { time: listened(card.secs, tag) })]
			};
		case 'streak':
			return {
				kicker: t('wrapped.streak_title'),
				big: t('wrapped.streak', { count: num.format(card.days) }),
				lines: [t('wrapped.streak_line')]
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
				lines: [],
				stats: card.shares.map(([source, n]) => ({
					value: percent(n),
					label: t(`wrapped.source_${source}`)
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
				big: t(`wrapped.personality.${card.personality}`),
				lines: [
					t(`wrapped.personality_line.${card.personality}`),
					...order[card.personality].map((k) => facts[k]).filter((f) => !!f)
				] as string[]
			};
		}
		case 'final':
			return {
				kicker: `${periodTitle(p)} · ${periodName(p, tag)}`,
				big: t('wrapped.minutes', { count: num.format(minutes) }),
				lines: [t(`wrapped.personality.${card.personality}`)],
				cover: r.topSongs[0]?.song.thumbnail,
				list: [
					...r.topArtists.slice(0, 1).map((a) => ({
						title: a.name,
						detail: t('wrapped.final_artist'),
						cover: photo(a)
					})),
					...r.topSongs.slice(0, 3).map((s) => ({
						title: s.song.title,
						detail: s.song.artists,
						cover: s.song.thumbnail
					}))
				]
			};
	}
}

/** What the picture is saved as: `Aura 2026-12 3.png`. */
export const imageName = (p: Period, index: number) => `Aura ${periodArg(p)} ${index + 1}.png`;
