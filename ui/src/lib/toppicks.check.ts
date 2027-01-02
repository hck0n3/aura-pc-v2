// Self-check for `toppicks.ts`:
//
//     node --experimental-strip-types ui/src/lib/toppicks.check.ts
import type { ArtistPage, BrowseItem, SongItem } from './api';
import {
	MOODS,
	MOOD_PARAMS,
	buildPicks,
	findMixes,
	moodFor,
	moodPlaylists,
	moodQueue,
	regionHints,
	releaseOf,
	weightedSample
} from './toppicks.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}
/** A die that repeats, so every run of this file draws the same row. */
function seeded(seed = 7) {
	return () => ((seed = (seed * 16807) % 2147483647) - 1) / 2147483646;
}
const song = (id: string, artists: string): SongItem => ({ video_id: id, title: id, artists });
const card = (kind: BrowseItem['kind'], id: string, title = id, subtitle?: string): BrowseItem => ({
	kind,
	id,
	title,
	subtitle,
	thumbnail: `${id}.jpg`
});
const page = (id: string, sections: ArtistPage['sections'] = [], photo = true): ArtistPage => ({
	name: id,
	thumbnail: photo ? `${id}.jpg` : undefined,
	channelId: id,
	subscribed: false,
	topSongs: [],
	sections
});
const who = (id: string) => ({ id, name: id });

// --- the row --------------------------------------------------------------------------------------
{
	const fans = { title: 'Fans might also like', items: [card('artist', 'A'), card('artist', 'X'), card('artist', 'Y'), card('artist', 'Z')] };
	const artists = ['A', 'B', 'C'].map((id) => ({ artist: who(id), page: page(id, id === 'A' ? [fans] : []) }));
	const release = releaseOf(who('B'), page('B', [{ title: 'Albums', items: [card('album', 'r', 'New', 'Album • 2026')] }]), 2026);
	const row = buildPicks({ artists, release, mixes: {}, hour: 10 }, seeded());
	ok(row[0].type === 'release', 'a new release leads');
	ok(
		row.map((p) => p.type).sort().join() ===
			'discovery,featured,mood,release,similar,similar,station',
		'every card this data can fill'
	);
	const similar = row.find((p) => p.type === 'similar' && p.artist.id === 'A');
	ok(similar?.type === 'similar' && similar.covers.join() === 'A.jpg,X.jpg,Y.jpg', 'their photo, then two others');
	const palettes = row.flatMap((p) => ('palette' in p ? [p.palette] : []));
	ok(new Set(palettes).size === palettes.length, 'no two cards share colours');

	const bare = buildPicks({ artists: [], release: null, mixes: {}, hour: 10 }, seeded());
	ok(bare.map((p) => p.type).sort().join() === 'mood,station', 'nothing played yet still has a row');
	const faceless = [{ artist: who('A'), page: page('A', [fans], false) }];
	ok(
		!buildPicks({ artists: faceless, release: null, mixes: {}, hour: 1 }, seeded()).some((p) => p.type === 'similar'),
		'no photo, no card'
	);
}
{
	const albums = (subtitle: string) => page('B', [{ title: 'Albums', items: [card('album', 'r', 'New', subtitle)] }]);
	ok(releaseOf(who('B'), albums('2025'), 2026) === null, 'last year is not new');
	ok(releaseOf(who('B'), page('B', [{ title: 'Featured on', items: [card('playlist', 'p', 'Hits 2026', '2026')] }]), 2026) === null, 'a playlist is no release');
}
{
	const mixes = findMixes([
		card('playlist', 'VLPLx', 'Discover Mix'),
		card('playlist', 'VLRDTMAK1', 'Mix de descubrimientos'),
		card('playlist', 'RDTMAK2', 'New Release Mix')
	]);
	ok(mixes.discover?.id === 'VLRDTMAK1' && mixes.new_release?.id === 'RDTMAK2', 'only the account’s own mixes');
}
{
	const picked = weightedSample(['a', 'b', 'c', 'd'], 3, seeded());
	ok(new Set(picked).size === 3, 'three different artists');
	ok(weightedSample(['a'], 3).length === 1, 'fewer than asked is all of them');
	for (let h = 0; h < 24; h++) ok(MOODS.includes(moodFor(h, seeded(h + 1))), 'a mood for every hour');
	ok(MOODS.every((m) => MOOD_PARAMS[m].startsWith('ggMPOg1u')), 'every mood has its category');
}

// --- what a mood plays -----------------------------------------------------------------------------
{
	const shelves = [
		{ title: 'Sad songs', items: [card('playlist', 'sad')] },
		{ title: 'Breakup songs', items: [card('playlist', 'break')] },
		{ title: 'Latin', items: [card('playlist', 'latin')] },
		{ title: 'Heartbreak videos', items: [card('song', 'v')] }
	];
	ok(moodPlaylists('heartbreak', shelves, ['latin'])[0].id === 'break', 'the mood’s word outranks the region');
	ok(moodPlaylists('love', shelves, ['latin'])[0].id === 'latin', 'the region decides when no word does');
	ok(moodPlaylists('love', [], []).length === 0, 'an empty category plays nothing');
	ok(regionHints('es-419').includes('latin') && regionHints('es').includes('latin'), 'any Spanish');
	ok(regionHints('en-US').length === 0, 'nothing to steer by');
}
{
	const songs = ['a1', 'a2', 'a3', 'b1', 'b2', 'c1', 'a1'].map((id) => song(id, id[0]));
	const queue = moodQueue(songs, [{ id: 'UCc', name: 'C', plays: 5, songs: [] }], seeded());
	ok(queue.length === 6, 'each song once');
	ok(queue[0].video_id === 'c1', 'somebody they play goes first');
	ok(queue.slice(1, 5).every((s, i) => s.artists !== queue[i].artists), 'no artist twice running');
}

console.log('ok');
