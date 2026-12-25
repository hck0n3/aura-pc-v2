// Self-check for `genre.ts`:
//
//     node --experimental-strip-types ui/src/lib/genre.check.ts
import type { SongItem } from './api';
import { albumsOf, onWhite, toneOf } from './genre.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}

for (const hex of ['#F28400', '#31AFF3', '#FFFFFF', '#FFD600', '#1EBD38']) {
	ok(onWhite(toneOf(hex)!) >= 4.5, `white reads on ${hex}`);
}
ok(toneOf('#253AB2') === '#253ab2', 'a dark one stays as YouTube has it');
ok(toneOf('red;}') === undefined && toneOf(null) === undefined, 'only a colour goes into the style');

const song = (id: string | undefined, album?: string) =>
	({ video_id: 'v', title: 't', artists: 'a', album_id: id, album }) as SongItem;
const found = albumsOf([song('M1', 'One'), song('M2', 'Two'), song('M1', 'One'), song(undefined, 'x')]);
ok(found.map((a) => a.id).join() === 'M1,M2', 'each record once, and only the ones with a page');
