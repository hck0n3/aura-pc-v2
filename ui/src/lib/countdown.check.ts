// Self-check for `countdown.ts`:
//
//     node --experimental-strip-types ui/src/lib/countdown.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant. Not imported by the app.
import { countdown } from './countdown.ts';

function same(ms: number, want: string): void {
	const got = countdown(ms);
	if (got !== want) throw new Error(`FAIL: countdown(${ms}) is ${got}, not ${want}`);
}

same(15 * 60_000, '15:00');
same(14 * 60_000 + 59_001, '15:00');
same(59_000, '0:59');
same(1, '0:01');
same(0, '0:00');
same(-500, '0:00');
same(60 * 60_000, '1:00:00');
same(3_725_000, '1:02:05');
console.log('countdown.check: ok');
