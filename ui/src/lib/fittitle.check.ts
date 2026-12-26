// Self-check for `fittitle.ts`:
//
//     node --experimental-strip-types ui/src/lib/fittitle.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant. Not imported by the app.
import { bigScale, cardFit, linesIn, pieces, rowFit } from './fittitle.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}
// Every character is 10px wide.
const cut = (s: string) => pieces(s, (p) => p.length * 10);

ok(cut('Shake Your Body').length === 3, 'one piece per word');
ok(cut('Shake Your')[1].gap === 10 && cut(' Shake')[0].gap === 0, 'the space before a word');
ok(cut('Anti-Hero').length === 2 && cut('Anti-Hero')[1].gap === 0, 'a hyphen breaks after itself');
ok(cut('夜に駆ける').length === 5, 'no spaces needed');
ok(cut('').length === 0 && linesIn([], 100) === 1, 'nothing');

ok(linesIn(cut('aaaa bbbb'), 90) === 1 && linesIn(cut('aaaa bbbb'), 89) === 2, 'wraps when full');
ok(linesIn(cut('aaaaaaaaaaa'), 100) === Infinity, 'a word that does not fit');

const words = (n: number) => cut(Array(n).fill('abcd').join(' '));
ok(bigScale(words(2), 200, 0.2) === 1, 'a short title is full size');
ok(bigScale(words(8), 200, 0.2) === 1, 'two full lines are full size');
const sizes = [8, 12, 20, 40].map((n) => bigScale(words(n), 200, 0.05));
ok(sizes.every((k, i) => i === 0 || k < sizes[i - 1]), 'the longer, the smaller');
for (const n of [12, 20, 40]) {
	const k = bigScale(words(n), 200, 0.05);
	ok(linesIn(words(n), 200 / k) * k <= 2, `${n} words stay within two lines' height`);
}
ok(bigScale(words(500), 200, 0.3) === 0.3, 'never under the smallest size');
ok(bigScale(cut('abcdefghijklmnopqrstuvwxyz'), 200, 0.2) < 0.8, 'a long word shrinks whole');

ok(linesIn(cut('ab abcdefghijkl'), 100, true) === 3, 'or that goes on over two lines');

ok(rowFit(words(3), 200).lines === 1 && rowFit(words(3), 200).size === 14, 'a row that fits');
ok(rowFit(words(6), 200).lines === 2, 'a row that needs two lines');
ok(rowFit(words(12), 200).size < rowFit(words(6), 200).size, 'and smaller when that is not enough');

for (const n of [1, 5, 10, 20, 30]) {
	const { lines, height } = rowFit(words(n), 200);
	ok(lines * height <= 40, `${n} words stay inside the row`);
}

ok(cardFit(words(3), 200, 14, 1).size === 14, 'a name that fits its card');
ok(cardFit(words(6), 200, 14, 1).lines === 2, 'a long one takes another line');
ok(cardFit(words(40), 200, 14, 1).size > 12, 'and never gets tiny: the card grows');
ok(cardFit(words(12), 200, 48, 2).size < 48, 'a heading gets smaller first');

console.log('ok');
