// Self-check for `shelfrows.ts`:
//
//     node --experimental-strip-types ui/src/lib/shelfrows.check.ts
import type { BrowseItem } from './api';
import { shelfRows } from './shelfrows.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}

const shelf = (title: string, n: number, kind = 'album') => ({
	title,
	items: Array.from({ length: n }, (_, i) => ({ id: `${title}${i}`, kind }) as BrowseItem)
});
const lines = (...s: ReturnType<typeof shelf>[]) =>
	shelfRows(s)
		.map((r) => r.map((x) => x.title).join('+'))
		.join(' ');

ok(lines(shelf('a', 1), shelf('b', 10)) === 'a+b', 'one record shares its line with the next shelf');
ok(lines(shelf('a', 10), shelf('b', 10)) === 'a b', 'full shelves keep their own');
ok(lines(shelf('a', 10), shelf('b', 2)) === 'a+b', 'a short one at the end joins the line above');
ok(lines(shelf('a', 1), shelf('b', 2), shelf('c', 9)) === 'a+b c', 'two at most to a line');
ok(lines(shelf('a', 1), shelf('b', 9), shelf('c', 1)) === 'a+b c', 'a line of two is full');
ok(lines(shelf('a', 1), shelf('b', 9, 'song')) === 'a b', 'songs keep their own line');
ok(lines(shelf('a', 1)) === 'a' && lines() === '', 'nothing to share with');
