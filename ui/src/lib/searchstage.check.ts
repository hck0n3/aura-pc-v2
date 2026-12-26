// Self-check for what the search field lays out (`searchstage.ts`), run by `pnpm test`:
//
//     node --experimental-strip-types ui/src/lib/searchstage.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant.
import { resultsOf, stageArtist, stageOf } from './searchstage.ts';
import type { ArtistPage, BrowseItem } from './api.ts';

function eq<T>(got: T, want: T, what: string): void {
	const [g, w] = [JSON.stringify(got), JSON.stringify(want)];
	if (g !== w) throw new Error(`FAIL: ${what}: got ${g}, want ${w}`);
}
const item = (kind: BrowseItem['kind'], id: string, runs?: BrowseItem['artistRuns']): BrowseItem => ({
	kind,
	id,
	title: id,
	artistRuns: runs
});
const ids = (list?: BrowseItem[]) => list?.map((i) => i.id);

const page: ArtistPage = {
	channelId: 'a',
	subscribed: false,
	topSongs: ['s1', 's2', 's3', 's4', 's5'].map((id) => ({ video_id: id, title: id, artists: 'A' })),
	sections: [
		{ title: '', items: ['d1', 'd2', 'd3', 'd4'].map((id) => item('album', id)) },
		{ title: '', items: ['p1', 'p2', 'p3'].map((id) => item('playlist', id)) },
		{ title: '', items: ['b1', 'b2', 'b3'].map((id) => item('artist', id)) }
	]
};

eq(stageOf([], page), null, 'nothing suggested, nothing laid out');
eq(stageArtist([]), undefined, 'and nobody to look up');
eq(stageArtist([item('artist', 'a')]), 'a', 'an artist is their own page');
eq(
	stageArtist([item('song', 's', [{ text: 'x' }, { text: 'A', id: 'a' }]), item('artist', 'z')]),
	'a',
	'a song is its artist, not another one offered'
);
eq(stageArtist([item('album', 'd'), item('artist', 'z')]), 'z', 'an album names nobody');

const full = stageOf([item('artist', 'a'), item('song', 's3'), item('album', 'd9')], page);
eq(full?.hero.id, 'a', 'the first suggestion is the best match');
eq(ids(full?.songs), ['s3', 's1', 's2', 's4'], 'suggested songs first, none twice');
eq(ids(full?.albums), ['d9', 'd1', 'd2'], 'suggested albums first');
eq(ids(full?.lists), ['p1', 'p2'], 'playlists when nobody else was suggested');

const two = stageOf([item('artist', 'a'), item('artist', 'c')], page);
eq(ids(two?.lists), ['c', 'b1'], 'a second artist suggested is shown');
const song = stageOf([item('song', 's1')], page);
eq(ids(song?.songs), ['s2', 's3', 's4', 's5'], 'the best match is not repeated under itself');
eq(ids(stageOf([item('artist', 'a')], null)?.songs), [], 'no page yet, only what was suggested');

// The results of a refused search: everything of the page, each once, the suggested first.
eq(resultsOf([], page), null, 'nothing suggested, the search failed');
const refused = resultsOf([item('artist', 'a'), item('song', 's2'), item('album', 'x')], page);
eq(ids(refused?.top), ['a'], 'the best match on top');
eq(ids(refused?.songs), ['s2', 's1', 's3', 's4', 's5'], 'its songs');
eq(ids(refused?.albums), ['x', 'd1', 'd2', 'd3', 'd4'], 'its albums');
eq(ids(refused?.artists), ['b1', 'b2', 'b3'], 'the artists like it');
eq(ids(refused?.playlists), ['p1', 'p2', 'p3'], 'and its playlists');
eq(ids(resultsOf([item('song', 's9')], null)?.top), ['s9'], 'with no page, what was suggested');

console.log('ok');
