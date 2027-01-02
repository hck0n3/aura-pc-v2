// Self-check for the helpers in `podcasts.ts`. Same shape as `ytlink.check.ts`:
//
//     node --experimental-strip-types ui/src/lib/podcasts.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant. Not imported by the app.
import {
	artistHref,
	bySeason,
	defaultRegion,
	isEpisodeId,
	minuteOf,
	REGIONS,
	unfinished
} from './podcasts.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}

ok(artistHref('UCabc') === '/artist/UCabc', 'a channel keeps its artist page');
ok(
	artistHref('PODCAST:https://a.b/c?d=1&e') === '/podcasts?feed=https%3A%2F%2Fa.b%2Fc%3Fd%3D1%26e',
	'a show opens by its whole feed address'
);
ok(isEpisodeId('https://a.b/c.mp3') && !isEpisodeId('dQw4w9WgXcQ'), 'episodes are addresses');

ok(defaultRegion(['es-HN', 'en-US']) === 'hn', 'the first language names the country');
ok(defaultRegion(['es', 'pt-BR']) === 'br', 'a language with no country is skipped');
ok(defaultRegion(['zh-Hant-TW']) === 'tw', 'a script is not a country');
ok(defaultRegion(['es-419']) === 'us' && defaultRegion([]) === 'us', 'no country is the US');
ok(new Set(REGIONS).size === REGIONS.length, 'no country twice');
ok(REGIONS[0] === 'us' && REGIONS.every((r) => /^[a-z]{2}$/.test(r)), 'two-letter codes');

const heard = (title: string, positionMs: number, finished: boolean, updatedAt: number) => ({
	title,
	positionMs,
	finished,
	updatedAt
});
const left = unfinished([
	heard('old', 5, false, 1),
	heard('done', 5, true, 9),
	heard('', 5, false, 8),
	heard('untouched', 0, false, 7),
	heard('new', 5, false, 2)
]);
ok(left.map((p) => p.title).join() === 'new,old', 'only what was left half way, newest first');
ok(
	unfinished(Array.from({ length: 20 }, (_, i) => heard('x', 1, false, i))).length === 15,
	'fifteen at most'
);

const groups = bySeason([{ season: 2 }, { season: 1 }, { season: 2 }, {}]);
ok(groups.map((g) => g.season).join() === '2,1,', 'seasons in feed order, none last here');
ok(groups[0].episodes.map((e) => e.index).join() === '0,2', "an episode keeps its place in the show");
ok(minuteOf(119_999) === 1, 'minutes already heard, not rounded up');

console.log('ok');
