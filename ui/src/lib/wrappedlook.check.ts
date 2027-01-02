// Self-check for the story's colours and its giant type (`wrappedlook.ts`), run by `pnpm test`:
//
//     node --experimental-strip-types ui/src/lib/wrappedlook.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant.
import { onWhite } from './genre.ts';
import { SWATCHES, fitText, swatch, wrapText } from './wrappedlook.ts';

function eq<T>(got: T, want: T, what: string): void {
	const [g, w] = [JSON.stringify(got), JSON.stringify(want)];
	if (g !== w) throw new Error(`FAIL: ${what}: got ${g}, want ${w}`);
}
const contrast = (a: string, b: string) => {
	const [x, y] = [onWhite(a), onWhite(b)];
	return Math.max(x, y) / Math.min(x, y);
};
for (const s of SWATCHES) {
	eq(contrast(s.ground, s.ink) >= 4.5, true, `words read on ${s.ground}`);
	eq(contrast(s.ground, s.pop) >= 3, true, `the figure reads on ${s.ground}`);
}
eq(swatch(SWATCHES.length), SWATCHES[0], 'round again');

// Every letter 60 wide at size 100.
const width = (s: string) => s.length * 60;
eq(wrapText('uno dos tres', 420, width), ['uno dos', 'tres'], 'breaks between words');
eq(wrapText('  ', 420, width), [], 'nothing to set');
eq(fitText('hola', 240, width, { max: 300 }), { size: 100, lines: ['hola'] }, 'as wide as its room');
eq(fitText('hola', 9999, width, { max: 300 }).size, 300, 'never over the largest');
eq(fitText('nico arce', 240, width, { max: 300 }), { size: 100, lines: ['nico', 'arce'] }, 'two lines make it bigger');
eq(fitText('nico arce', 240, width, { max: 300, lines: 1 }).lines, ['nico arce'], 'one when one is asked');
eq(fitText('x'.repeat(400), 240, width, { max: 300 }).size, 24, 'never under the smallest');

console.log('ok');
