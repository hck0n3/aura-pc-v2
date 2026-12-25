// Self-check for `version.ts`, the updater's version ordering. No test runner in `ui/`:
//
//     node --experimental-strip-types ui/src/lib/version.check.ts
//
// The bug this guards: splitting `1.1.0-rc.1` on dots made `0-rc` a NaN, so every RC compared as
// neither newer nor older, and the banner called the step from 1.1.0-rc.2 to 1.1.0 a rollback.
import { followsBeta, isNewer, isPrerelease, newsDue, quietCheckDue } from './version.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}

ok(isNewer('1.0.1', '1.0.0'), 'patch');
ok(!quietCheckDue(1000, 60_000), 'alt-tabbing does not ask again');
ok(quietCheckDue(1000, 6 * 60_000), 'coming back after a while does');
ok(quietCheckDue(9_000_000, 1000), 'and so does a clock set back');
ok(!followsBeta(undefined), 'betas are off until switched on');
ok(!followsBeta('stable'), 'switched off stays off');
ok(followsBeta('beta'), 'switched on receives them');
ok(isNewer('1.10.0', '1.9.0'), 'numeric, not lexical');
ok(!isNewer('1.0.0', '1.0.0'), 'equal is not newer');
ok(isNewer('1.1.0', '1.1.0-rc.2'), 'a release outranks its RCs');
ok(!isNewer('1.1.0-rc.2', '1.1.0'), 'an RC is below its release');
ok(isNewer('1.1.0-rc.1', '1.0.9'), 'an RC is above the previous release');
ok(!isNewer('1.0.9', '1.1.0-rc.1'), 'a stable fix is below the next RC');
ok(isNewer('1.1.0-rc.10', '1.1.0-rc.9'), 'rc.10 > rc.9');
ok(isNewer('1.1.0-rc.1', '1.1.0-beta.3'), 'rc > beta');
ok(!isNewer('garbage', '1.0.0') && !isNewer('1.0.0', 'garbage'), 'unparseable is never newer');
ok(isPrerelease('1.1.0-rc.1') && !isPrerelease('1.1.0'), 'isPrerelease');
ok(newsDue(undefined, '1.6.0') === 'note', 'a new install is not told what changed');
ok(newsDue('', '1.6.0-rc.15') === 'show', 'the update that brings the news shows its own');
ok(newsDue('1.6.0-rc.15', '1.6.0') === 'show', 'an update shows them');
ok(newsDue('1.6.0', '1.6.0') === 'nothing', 'once');
ok(newsDue('1.6.0', '1.6.0-rc.15') === 'note', 'going back does not');
console.log('ok');
