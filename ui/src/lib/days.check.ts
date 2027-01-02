// Self-check for the history's days (`days.ts`), run by `pnpm test`:
//
//     node --experimental-strip-types ui/src/lib/days.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant.
import { byDay } from './days.ts';
import type { SongItem } from './api';

const now = new Date(2026, 11, 25, 1, 0);
const at = (d: Date) => Math.floor(d.getTime() / 1000);
const play = (d: Date, id: string) => ({ playedAt: at(d), song: { video_id: id } as SongItem });
const got = byDay(
	[
		play(new Date(2026, 11, 25, 0, 5), 'a'),
		play(new Date(2026, 11, 24, 23, 55), 'b'),
		play(new Date(2026, 11, 24, 8, 0), 'c'),
		play(new Date(2025, 11, 25, 12, 0), 'd')
	],
	'es',
	now
);
const said = got.map((g) => `${g.title}:${g.items.map((s) => s.video_id).join('')}`).join('|');
const want = 'Hoy:a|Ayer:bc|Jueves, 25 de diciembre de 2025:d';
if (said !== want) throw new Error(`got ${said}, want ${want}`);
if (byDay([], 'zh_Hans', now).length) throw new Error('no plays, no days');
console.log('ok');
