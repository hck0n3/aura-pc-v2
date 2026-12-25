// Self-check for the recap's calendar and cards (`wrapped.ts`), run by `pnpm test`:
//
//     node --experimental-strip-types ui/src/lib/wrapped.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant.
import type { Recap } from './api';
import {
	cardsOf,
	changeFrom,
	homeYear,
	longestStreak,
	monthNow,
	parsePeriod,
	periodArg,
	personality,
	rangeBefore,
	rangeOf,
	sinceOf,
	soundsOf,
	sourceShares,
	timeline,
	topGenre,
	yearNow
} from './wrapped.ts';

function eq<T>(got: T, want: T, what: string): void {
	const [g, w] = [JSON.stringify(got), JSON.stringify(want)];
	if (g !== w) throw new Error(`FAIL: ${what}: got ${g}, want ${w}`);
}
const at = (...d: [number, number, number, number?]) => Math.floor(new Date(...d).getTime() / 1000);

// --- the calendar ---------------------------------------------------------------------------------
eq(parsePeriod('2026-12'), { year: 2026, month: 11 }, 'a month');
eq([parsePeriod('2026-13'), parsePeriod('26'), parsePeriod('2026-1')], [null, null, null], 'junk');
eq(periodArg({ year: 2026, month: 0 }), '2026-01', 'and back');
eq(yearNow(new Date(2027, 0, 7)).year, 2026, 'the first week still shows the year that ended');
eq(yearNow(new Date(2027, 0, 8)).year, 2027, 'and then the new one');
eq(monthNow(new Date(2027, 0, 3)), { year: 2026, month: 11 }, 'the first week, last month');
eq([homeYear(new Date(2026, 10, 30)), homeYear(new Date(2026, 11, 1))], [null, 2026], 'Home: from December');
eq([homeYear(new Date(2027, 0, 16)), homeYear(new Date(2027, 0, 17))], [2026, null], 'to January 16');
eq(rangeOf({ year: 2026, month: 11 }), [at(2026, 11, 1), at(2027, 0, 1)], 'December ends with the year');
eq(rangeBefore({ year: 2026, month: 11 }, new Date(2026, 11, 10, 15)), [at(2026, 10, 1), at(2026, 10, 10, 15)], 'up to the same point');
eq(rangeBefore({ year: 2026, month: 2 }, new Date(2026, 2, 31, 9)), [at(2026, 1, 1), at(2026, 1, 28, 9)], 'March 31 against February 28');
eq(rangeBefore({ year: 2026, month: 10 }, new Date(2026, 11, 10)), [at(2026, 9, 1), at(2026, 10, 1)], 'a finished month against all of the one before');

// --- the numbers ----------------------------------------------------------------------------------
eq(longestStreak([['2026-02-27', 1], ['2026-02-28', 1], ['2026-03-01', 1], ['2026-03-03', 1]]), 3, 'over a month end');
eq(longestStreak([]), 0, 'none');
eq(sourceShares([1, 1, 1]).map(([, n]) => n).reduce((a, b) => a + b), 100, 'adds up to 100');
eq(sourceShares([0, 1, 200]), [], 'one real source is no news');
eq(sourceShares([100, 0, 300]), [['online', 75], ['device', 25]], 'biggest first');
eq(timeline({ year: 2026, month: 1 }, [['2026-02-28', 9]]).length, 28, 'a bar per day');
eq(timeline({ year: 2026 }, [['2026-02-01', 4], ['2026-02-28', 5]])[1], 9, 'or per month');

const hours = (h: number, secs: number) => {
	const out = new Array(168).fill(0);
	out[24 + h] = secs;
	return out;
};
const artist = (secs: number) => ({ name: 'Ana', id: null, thumbnail: null, plays: 5, secs });
const base: Recap = {
	secs: 6000,
	plays: 20,
	songs: 8,
	artists: 5,
	days: [['2026-12-01', 3000], ['2026-12-02', 3000]],
	hours: hours(14, 6000),
	topSongs: [],
	topArtists: [artist(600)],
	topAlbums: [],
	newArtists: 0,
	topNewArtist: null,
	firstSong: null,
	sources: [0, 0, 6000],
	before: [6000, 20],
	firstAt: at(2026, 0, 1)
};
eq(personality(base), 'all_rounder', 'nothing stands out');
eq(personality({ ...base, hours: hours(23, 6000), topArtists: [artist(6000)] }), 'night_owl', 'the first rule wins');
eq(personality({ ...base, topArtists: [artist(1800)] }), 'loyal_fan', '30% is enough');
eq(personality({ ...base, artists: 10, newArtists: 4 }), 'explorer', '4 new of 10');

const heard = [['Ana', 50], ['Beto', 40], ['Carla', 30], ['Dani', 90]].map(([name, secs]) => ({ ...artist(+secs), name: `${name}` }));
eq(topGenre(heard, { Ana: 'Rock', Beto: 'Pop', Carla: 'Pop', Dani: '' }), 'Pop', 'by time, together; an unknown one counts for none');
eq(topGenre(heard, {}), null, 'none known');

const december = { year: 2026, month: 11 };
const later = new Date(2027, 1, 1);
eq(changeFrom({ ...base, before: [3000, 20] }, december, later), Math.trunc((6000 / (3000 * 31 / 30) - 1) * 100), 'at the same pace: 31 days against 30');
eq(changeFrom({ ...base, before: [60, 1] }, december, later), null, 'too little before');
eq(changeFrom({ ...base, firstAt: at(2026, 10, 5) }, december, later), null, 'half a month is not that month');
eq(sinceOf({ ...base, firstAt: at(2026, 11, 1, 9) }, december), null, 'from its first day');
eq(sinceOf({ ...base, firstAt: at(2026, 11, 4) }, december), at(2026, 11, 4), 'from the 4th');

eq(cardsOf({ ...base, plays: 9 }, december, later), null, 'too few plays');
eq(cardsOf({ ...base, secs: 29 * 60 }, december, later), null, 'too little time');
eq(
	cardsOf(base, december, later)!.map((c) => c.kind),
	['intro', 'minutes', 'weekday', 'hour', 'artists', 'artist_share', 'day', 'streak', 'personality', 'final'],
	'only the cards with something to say, in order'
);


const tune = (id: string, artists: string, plays: number) => ({
	song: { video_id: id, title: id, artists },
	plays,
	secs: plays * 200
});
const full: Recap = { ...base, topSongs: [tune('z', 'Beto', 9), tune('a', 'Ana', 5), tune('m', 'Phoenix Rising', 2)] };
const told = cardsOf(full, december, later)!;
const guess = told.find((c) => c.kind === 'guess');
eq(guess?.kind === 'guess' && [guess.songs.map((s) => s.video_id), guess.answer], [['a', 'm', 'z'], 'z'], 'not in the order of the answer');
const sounds = Object.fromEntries(soundsOf(told, full).map((s, i) => [told[i].kind, s?.video_id]));
eq([sounds.intro, sounds.artists, sounds.songs, sounds.repeated, sounds.final], ['z', 'a', 'z', 'z', 'z'], 'each card its own number one');
eq(sounds.guess, undefined, 'the question keeps quiet about its answer');
eq(sounds.minutes, 'a', 'a card about time opens with one not heard yet');
eq(soundsOf(cardsOf(base, december, later)!, base).every((s) => !s), true, 'nothing to play, nothing played');

console.log('ok');
