// Self-check for `playlistcover.ts` and `playlistfacts.ts`:
//
//     node --experimental-strip-types ui/src/lib/playlistcover.check.ts
import type { SongItem } from './api';
import { hueOf, isFramed, lightOf, maybeCollage, whiteContrast } from './playlistcover.ts';
import { topArtists } from './playlistfacts.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}

ok(maybeCollage('https://yt3.googleusercontent.com/abc=s576'), "YouTube's own 2x2 picture");
ok(!maybeCollage('https://yt3.googleusercontent.com/abc=w544-h544-l90-rj'), 'a cover somebody chose');
ok(!maybeCollage(undefined), 'no picture');

ok(isFramed(undefined) && isFramed('https://i.ytimg.com/vi/abcdefghijk/hqdefault.jpg'), "YouTube's");
ok(isFramed('https://lh3.googleusercontent.com/abc=w544-h544-l90-rj'), "Google's CDN");
ok(!isFramed('https://yt3.ggpht.com/abc=s576?studio_square_thumbnail'), 'uploaded by hand');
ok(!isFramed('/home/me/cover.png') && !isFramed('https://i.scdn.co/image/abc'), 'not YouTube');
ok(!isFramed('https://evil.test/ytimg.com/'), 'the host decides');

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
