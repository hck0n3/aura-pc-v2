// Self-check for `pagekeep.ts`:
//
//     node --experimental-strip-types ui/src/lib/pagekeep.check.ts
import { keeps, toKeep } from './pagekeep.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}
const rows = (n: number) => Array.from({ length: n }, (_, i) => ({ video_id: `v${i}` }));

// --- what comes off YouTube is kept, what is on this machine already is not ----------------------
for (const key of ['home', 'home:abc', 'playlist:VLRD1', 'playlist:VLRD1:title', 'album:MPREb_1', 'artist:UC1'])
	ok(keeps(key), key);
for (const key of ['playlist:AURA-LIST:sp:1', 'album:AURA-REL:1', 'playlist:AURA_ON_REPEAT', 'playlist:LOCALPLAYLIST:1', 'album:LOCALALBUM:1', 'library:songs', 'history'])
	ok(!keeps(key), key);

// --- a list read whole is kept whole; one that isn't, its first page, and says so ------------------
{
	const whole = toKeep('playlist:VL1', { items: rows(250) })!;
	ok(!whole.part && (whole.data as { items: unknown[] }).items.length === 250, 'whole');
	const part = toKeep('playlist:VL1', { items: rows(250), continuation: 'x' })!;
	const page = part.data as { items: unknown[]; continuation?: string };
	ok(part.part && page.items.length === 100 && !page.continuation, 'part');
	ok(toKeep('playlist:VL1', { items: [] }) === null, 'an empty list is not kept');
	ok(toKeep('playlist:VL1', { items: rows(2_001) }) === null, 'a huge list is not kept');
}
console.log('ok');
