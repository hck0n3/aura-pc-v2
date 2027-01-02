// Self-check for the track list columns (`trackcolumns.ts`), run by `pnpm test`:
//
//     node --experimental-strip-types ui/src/lib/trackcolumns.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant.
import {
	addedLabel,
	availableColumns,
	COLUMNS,
	DEFAULT_COLUMNS,
	fitColumns,
	parseColumns,
	storeColumns
} from './trackcolumns.ts';
import type { SongItem } from './api.ts';

function eq<T>(got: T, want: T, what: string): void {
	const [g, w] = [JSON.stringify(got), JSON.stringify(want)];
	if (g !== w) throw new Error(`FAIL: ${what}: got ${g}, want ${w}`);
}

const song = (extra: Partial<SongItem> = {}): SongItem => ({
	video_id: 'v',
	title: 't',
	artists: 'a',
	...extra
});

// Only what some row can fill.
const always = ['artists', 'mine', 'fav', 'downloaded', 'duration'];
eq(availableColumns([song()]), always, 'bare rows');
eq(
	availableColumns([
		song(),
		song({ album: 'X', year: '2026', added_at: 1, added_by_avatars: ['a.jpg'], play_count: '5M' })
	]),
	['artists', 'album', 'year', 'added', 'by', 'plays', 'mine', 'fav', 'downloaded', 'duration'],
	'one full row is enough'
);
eq(
	availableColumns([song({ album: 'X', play_count: '5M' })], true),
	['artists', 'plays', 'mine', 'fav', 'downloaded', 'duration'],
	'album page drops Album'
);
eq(availableColumns([]), ['mine', 'duration'], 'empty list');
eq(availableColumns([song({ artists: ' ' })]), always.slice(1), 'no artist, no Artists');
eq(availableColumns([song({ video_id: 'LOCAL:1' })]), ['artists', 'mine', 'duration'], 'files are not rated or downloaded');
eq(availableColumns([song({ added_by_avatars: [] })]), always, 'no avatars is no Added by');
eq(
	availableColumns([song()], true, { genre: () => 'Pop', year: () => '2026' }),
	['artists', 'genre', 'year', 'mine', 'fav', 'downloaded', 'duration'],
	'what came in later'
);

// Narrow lists drop Date added first and Favourite last.
const all = [...COLUMNS];
const less = (...gone: string[]) => all.filter((c) => !gone.includes(c));
eq(fitColumns(all, 1300), all, 'wide list keeps everything');
eq(fitColumns(all, 1000), less('added'), 'Date added goes first');
eq(fitColumns(all, 900), less('added', 'artists'), 'then Artists, back under the title');
eq(fitColumns(all, 720), less('added', 'artists', 'mine', 'genre'), 'then Your plays and Genre');
eq(fitColumns(all, 0), ['plays', 'duration'], 'unmeasured included');

// Stored choice: unknown ids dropped, our order, broken values fall back.
eq(parseColumns('{"on":["duration","album","bogus"]}'), ['album', 'duration'], 'reordered + unknown');
eq(parseColumns('{"on":[]}'), [], 'everything off stays off');
eq(parseColumns(storeColumns(['plays', 'fav'])), ['plays', 'fav'], 'there and back');
eq(
	parseColumns('["album"]'),
	['artists', 'album', 'genre', 'year', 'fav', 'downloaded'],
	'a list from before the later columns gets them'
);
eq(parseColumns(null), DEFAULT_COLUMNS, 'nothing stored');
eq(parseColumns('{oops'), DEFAULT_COLUMNS, 'broken JSON');
eq(parseColumns('"album"'), DEFAULT_COLUMNS, 'not a list');

// Date added: always the day, however recent.
const day = 1_755_417_934; // 2025-08-17 08:05 UTC
eq(addedLabel(day, 'en-US'), 'Aug 17, 2025', 'a date');
eq(addedLabel(Math.floor(Date.now() / 1000) - 30, 'en-US').includes('ago'), false, 'never a distance');

console.log('ok');
