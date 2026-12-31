// Self-check for sharing a piece of a lyric (`lyricshare.ts`):
//     node --experimental-strip-types ui/src/lib/lyricshare.check.ts
import { MAX_LINES, shareText, toggleLine } from './lyricshare.ts';

function eq(got: unknown, want: unknown, what: string): void {
	if (JSON.stringify(got) !== JSON.stringify(want))
		throw new Error(`FAIL: ${what}: ${JSON.stringify(got)}`);
}

eq(toggleLine([], 4), [4], 'the first line');
eq(toggleLine([4], 2), [2, 4], 'kept in the order they are sung');
eq(toggleLine([2, 4], 2), [4], 'a second click takes it out');
const full = Array.from({ length: MAX_LINES }, (_, i) => i);
eq(toggleLine(full, 40), null, 'no more than fit in the picture');
eq(toggleLine(full, 0)?.length, MAX_LINES - 1, 'taking one out still works when full');

eq(
	shareText(['She was more', 'like a beauty queen'], 'Billie Jean', 'Michael Jackson', 'https://x'),
	'"She was more\nlike a beauty queen"\n\nBillie Jean - Michael Jackson\nhttps://x',
	'as Aura on Android writes it'
);
eq(
	shareText(['La la'], 'Mine', '', null),
	'"La la"\n\nMine',
	'a file on this computer has no link, and may have no artist'
);
console.log('ok');
