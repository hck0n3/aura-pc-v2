// Self-check for `autoopen.ts`:
//
//     node --experimental-strip-types ui/src/lib/autoopen.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant. Not imported by the app.
import { opensForVideo } from './autoopen.ts';

function same(what: string, got: boolean, want: boolean): void {
	if (got !== want) throw new Error(`FAIL: ${what}: ${got}, not ${want}`);
}

const video = { isVideo: true };
same('a video just started', opensForVideo(1000, video, 3000), true);
same('a song just started', opensForVideo(1000, { isVideo: false }, 3000), false);
same('a video the queue reached', opensForVideo(null, video, 3000), false);
same('a press that never played', opensForVideo(1000, video, 60_000), false);
same('a podcast episode', opensForVideo(1000, { isVideo: true, isEpisode: true }, 3000), false);
same('a broadcast', opensForVideo(1000, { isVideo: true, live: true }, 3000), false);
console.log('ok');
