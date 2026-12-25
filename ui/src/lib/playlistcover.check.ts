// Self-check for `playlistcover.ts` and `playlistfacts.ts`:
//
//     node --experimental-strip-types ui/src/lib/playlistcover.check.ts
import type { SongItem } from './api';
import { firstCover, hueOf, lightOf, maybeCollage, whiteContrast } from './playlistcover.ts';
import { topArtists } from './playlistfacts.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}

ok(maybeCollage('https://yt3.googleusercontent.com/abc=s576'), "YouTube's own 2x2 picture");
ok(!maybeCollage('https://yt3.googleusercontent.com/abc=w544-h544-l90-rj'), 'a cover somebody chose');
ok(!maybeCollage(undefined), 'no picture');

const id = 'a'.repeat(40);
ok(
	firstCover(`https://mosaic.scdn.co/640/${id}${'b'.repeat(120)}`) === `https://i.scdn.co/image/${id}`,
	"the first of Spotify's four"
);
ok(firstCover('/home/me/cover.png') === '/home/me/cover.png', 'any other as it is');
ok(firstCover(null) === undefined, 'none');

// "PL1".hashCode() is 79285 in Java: slot 1 of 12.
ok(hueOf('PL1') === 30 && hueOf('VLPL1') === 30, "Android's colour, with or without VL");
for (let hue = 0; hue < 360; hue += 30) ok(whiteContrast(hue, lightOf(hue)) >= 4.5, 'the mark reads');

const song = (runs: { text: string; id?: string }[]): SongItem =>
	({ video_id: 'v', title: 't', artists: '', artist_runs: runs }) as SongItem;
const top = topArtists([
	song([{ text: 'Ana', id: 'A' }]),
	song([{ text: 'Beto', id: 'B' }, { text: ' & ' }, { text: 'Ana', id: 'A' }]),
	song([{ text: 'Nadie' }]),
	song([{ text: 'Ana', id: 'A' }, { text: 'Ana', id: 'A' }])
]);
ok(top.map((a) => `${a.name}${a.songs}`).join() === 'Ana3,Beto1', 'counted once a song, most first');

console.log('playlistcover: ok');
