// Self-check for `homehero.ts`:
//
//     node --experimental-strip-types ui/src/lib/homehero.check.ts
import type { SongItem } from './api';
import { dayKey, dayLead, dayQueue, epochDay, fromToday, isBy, nameKey, scallop } from './homehero.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}
const song = (id: string, artists: string, artist_id?: string): SongItem => ({
	video_id: id,
	title: id,
	artists,
	artist_id
});

// --- the day turns at local midnight, and turns the artist with it ------------------------------
{
	const late = new Date(2026, 11, 24, 23, 59);
	const early = new Date(2026, 11, 25, 0, 1);
	ok(dayKey(late) === '2026-12-24' && dayKey(early) === '2026-12-25', 'the key is the local day');
	ok(epochDay(early) - epochDay(late) === 1, 'one day apart across midnight');
	ok(fromToday(['a', 'b', 'c'], 4).join() === 'b,c,a', 'the rest follow the day in order');
	ok(fromToday(['a', 'b', 'c'], -1).join() === 'c,a,b', 'a negative day still lands in the list');
	ok(fromToday([], 4).length === 0, 'nobody played');
}

// --- the queue ----------------------------------------------------------------------------------
{
	const mar = { id: 'UCm', name: 'Mar Sandoval', plays: 9, songs: [song('top', 'Mar Sandoval', 'UCm')] };
	const quick = [song('x', 'Other'), song('m', 'MAR SANDOVAL'), song('y', 'Other')];
	ok(dayQueue(mar, quick).map((s) => s.video_id).join() === 'm,x,y', 'theirs in Quick picks lead');
	const none = [song('x', 'Other'), song('y', 'Other')];
	ok(dayQueue(mar, none).map((s) => s.video_id).join() === 'top,x,y', 'else their most played');
	ok(dayQueue(null, [...none, none[0]]).length === 2, 'no artist: Quick picks, each once');
	ok(dayLead(mar, quick)?.video_id === 'm', 'the cover that may move is theirs');
	ok(dayLead({ ...mar, songs: [song('g', 'Ana, Mar Sandoval'), song('h', 'Mar Sandoval, Ana')] }, none)?.video_id === 'h', 'not where they are the guest');
	ok(dayLead({ ...mar, songs: [] }, none) === undefined, "nobody else's over their photo");
	ok(dayLead(null, none)?.video_id === 'x', 'no artist: the cover shown');
	ok(isBy(song('d', 'Ana, Mar Sandoval & Luz'), mar), 'one name of several');
	ok(!isBy(song('d', 'Mar Sandoval Jr'), mar), 'not a name that only starts the same');
	ok(nameKey(' Beyoncé! ') === 'beyoncé', 'punctuation and case drop, letters stay');
}

ok(/^M50\.00 0\.00L/.test(scallop()) && scallop().endsWith('Z'), 'the badge starts on a lobe');

console.log('ok');
