// Self-check for how much of a list its shuffle has played (`shufflememory.ts`), run by `pnpm test`:
//
//     node --experimental-strip-types ui/src/lib/shufflememory.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant.
import { shuffleProgress } from './shufflememory.ts';

function eq<T>(got: T, want: T, what: string): void {
	const [g, w] = [JSON.stringify(got), JSON.stringify(want)];
	if (g !== w) throw new Error(`FAIL: ${what}: got ${g}, want ${w}`);
}

const list = (...ids: string[]) => ids.map((video_id) => ({ video_id }));

eq(
	shuffleProgress(['a', 'gone'], list('a', 'b', 'a')),
	{ heard: 1, total: 2 },
	'a song that left the list is not counted, and one listed twice counts once'
);
eq(shuffleProgress([], list('a')), { heard: 0, total: 1 }, 'nothing heard');
eq(shuffleProgress(['b', 'a'], list('a', 'b')), { heard: 2, total: 2 }, 'all heard');
eq(
	shuffleProgress(['a', 'z'], list('a', 'b'), true),
	{ heard: 2 },
	'part of the list is loaded: what was heard may be further down it'
);

console.log('ok');
