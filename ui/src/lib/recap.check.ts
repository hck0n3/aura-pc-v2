// Self-check for the year's story (`recap.ts`), run by `pnpm test`:
//
//     node --experimental-strip-types ui/src/lib/recap.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant.
import { heatWeeks, longestRun, previewAt } from './recap.ts';

function eq<T>(got: T, want: T, what: string): void {
	const [g, w] = [JSON.stringify(got), JSON.stringify(want)];
	if (g !== w) throw new Error(`FAIL: ${what}: got ${g}, want ${w}`);
}

eq(longestRun([]), 0, 'no days, no streak');
eq(
	longestRun([['2026-02-27', 1], ['2026-02-28', 1], ['2026-03-01', 1], ['2026-03-03', 1]]),
	3,
	'a run across a month end'
);
eq(longestRun([['2026-03-28', 1], ['2026-03-29', 1], ['2026-03-30', 1]]), 3, 'across a clock change');
eq(longestRun([['2026-12-31', 1], ['2027-01-01', 1]]), 2, 'across a year end');

eq([previewAt('3:00'), previewAt('1:00'), previewAt(null)], [60, 15, 0], 'a third in, 45 s left');

// The song grid: Sunday-first columns, blanks outside the range, a month named where it starts.
const grid = heatWeeks(
	[['2026-09-29', 2], ['2026-10-01', 5], ['2026-10-14', 1]],
	new Date(2026, 8, 29, 15), // a Tuesday, mid-afternoon: the day counts whole
	new Date(2026, 9, 14, 9)
);
eq(grid.length, 3, 'three weeks touched');
eq(grid[0].days, [null, null, 2, 0, 5, 0, 0], 'the first week opens on Tuesday 29 September');
eq(grid[2].days, [0, 0, 0, 1, null, null, null], 'and the last closes on Wednesday 14 October');
eq(grid[0].month?.getDate(), 1, 'October is named over the week holding its 1st');
eq(grid[1].month, null, 'no name where no month starts');
const march = heatWeeks([], new Date(2026, 2, 1), new Date(2026, 2, 31));
eq(march.flatMap((w) => w.days).filter((n) => n !== null).length, 31, 'every March day once, clock change or not');
eq(heatWeeks([], new Date(2026, 10, 8), new Date(2026, 11, 31))[0].month?.getDate(), 8, 'a first column names its month');
eq(heatWeeks([], new Date(2026, 10, 25), new Date(2026, 11, 31))[0].month, null, 'unless December would sit on it');

console.log('ok');
