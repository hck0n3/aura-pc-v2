// When the big player opens by itself: what the user just started turned out to be a video. Music
// never does it, nor does a video the queue reaches on its own. Pure, so `autoopen.check.ts` runs it.
import type { NowPlaying } from './api';

/** How long a press waits for its track to start. One that never does must not leave the next
 *  video of the queue opening the player. */
const WAIT_MS = 30_000;

/** `pressedAt`: when the user started something that has not begun playing, or null. A podcast
 *  episode counts as a video to YouTube, and a broadcast has no picture to show here. */
export const opensForVideo = (
	pressedAt: number | null,
	n: Pick<NowPlaying, 'isVideo' | 'isEpisode' | 'live'>,
	now: number
): boolean =>
	pressedAt !== null && now - pressedAt < WAIT_MS && !!n.isVideo && !n.isEpisode && !n.live;
