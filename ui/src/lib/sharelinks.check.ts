// Self-check for `sharelinks.ts`:
//
//     node --experimental-strip-types ui/src/lib/sharelinks.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant. Not imported by the app.
import { shareLink } from './sharelinks.ts';

function eq(got: string, want: string, what: string): void {
	if (got !== want) throw new Error(`FAIL: ${what}\n  got  ${got}\n  want ${want}`);
}

const song = { kind: 'song', id: 'dQw4w9WgXcQ' };
eq(shareLink(song, true), 'https://song.link/y/dQw4w9WgXcQ', 'a song opens in any service');
eq(shareLink(song, false), 'https://music.youtube.com/watch?v=dQw4w9WgXcQ', 'switched off');
// song.link has nowhere to put the time, and a link that drops it is not what was asked for.
eq(shareLink(song, true, 83.9), 'https://music.youtube.com/watch?v=dQw4w9WgXcQ&t=83', 'start at');
eq(shareLink(song, true, 0), 'https://song.link/y/dQw4w9WgXcQ', 'from the beginning');

const wrap = 'https://song.link/https://music.youtube.com/';
// song.link knows an album by its playlist, not by its page.
eq(shareLink({ kind: 'album', id: 'MPREb_x' }, true, null, 'OLAK5uy_y'), `${wrap}playlist?list=OLAK5uy_y`, 'album');
eq(shareLink({ kind: 'album', id: 'MPREb_x' }, true), `${wrap}browse/MPREb_x`, 'album without its playlist');
eq(shareLink({ kind: 'album', id: 'MPREb_x' }, false, null, 'OLAK5uy_y'), 'https://music.youtube.com/browse/MPREb_x', 'album, off');
eq(shareLink({ kind: 'artist', id: 'UCx' }, true), `${wrap}channel/UCx`, 'artist');
eq(shareLink({ kind: 'playlist', id: 'VLPLx' }, true), `${wrap}playlist?list=PLx`, 'playlist without its VL');

console.log('ok');
