// Self-check for `offlinepolicy.ts`:
//
//     node --experimental-strip-types ui/src/lib/offlinepolicy.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant. Not imported by the app.
import { offlineNow, watchNetwork } from './offlinepolicy.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}

// --- what the pages show ------------------------------------------------------------------------
ok(offlineNow(true, false, true) === 'manual', 'the switch wins with a network to spare');
ok(offlineNow(true, true, false) === 'manual', 'and says it was the switch');
ok(offlineNow(false, true, false) === 'auto', 'no network, by itself');
ok(offlineNow(false, false, false) === null, 'not by itself when switched off');
ok(offlineNow(false, true, true) === null, 'connected');

// --- deciding there is no network ---------------------------------------------------------------
function rig(reachable: boolean) {
	const seen: boolean[] = [];
	const timers: (() => void)[] = [];
	const network = { reachable };
	return {
		network,
		watch: watchNetwork({
			set: (online) => seen.push(online),
			reach: async () => network.reachable,
			wait: (f) => {
				timers.push(f);
				return () => timers.splice(timers.indexOf(f), 1);
			},
			backOnline: () => {}
		}),
		seen,
		timers
	};
}
const settle = () => new Promise((r) => setTimeout(r, 0));

const blip = rig(true);
blip.watch.lost();
blip.watch.found();
ok(blip.timers.length === 0 && !blip.seen.includes(false), 'a short drop is not an outage');

const lie = rig(true);
lie.watch.lost();
lie.timers[0]();
await settle();
ok(!lie.seen.includes(false), 'the system says no network, but YouTube answers');

const out = rig(false);
out.watch.lost();
out.watch.lost();
ok(out.timers.length === 1, 'one wait at a time');
out.timers[0]();
await settle();
ok(out.seen.at(-1) === false, 'really out');
out.watch.found();
await settle();
ok(out.seen.at(-1) === false, 'an adapter that is up with nothing behind it');
out.network.reachable = true;
out.watch.found();
await settle();
ok(out.seen.at(-1) === true, 'back at once');

console.log('ok');
