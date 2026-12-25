// node --experimental-strip-types src/lib/localshelves.check.ts
import { leadArtist, mergeShelves } from './localshelves.ts';

const same = (got: unknown, want: unknown) => {
	const [a, b] = [JSON.stringify(got), JSON.stringify(want)];
	if (a !== b) throw new Error(`${a} instead of ${b}`);
};

const song = (video_id: string, artist?: string) =>
	({ video_id, title: video_id, artists: artist ?? 'X', artist_id: artist && `UC${artist}` }) as never;
const album = (id: string) => ({ kind: 'album', id, title: id }) as never;

const down = {
	albums: [album('MPREa')],
	eps: [],
	singles: [],
	playlists: [],
	songs: [song('a', 'Ana'), song('b', 'Ana'), song('c', 'Beto')],
	bytes: 0,
	covered: ['LOCALALBUM:a', 'LOCAL:/a.mp3'],
	files: { 'LOCALALBUM:e': 'ep' as const }
};
const m = mergeShelves(down, {
	albums: [album('LOCALALBUM:a'), album('LOCALALBUM:e'), album('LOCALALBUM:o')],
	artists: [{ kind: 'artist', id: 'LOCALARTIST:ana', title: 'ana' } as never],
	// A download under its path, one under its YouTube id, and a file of the user's own.
	songs: [song('LOCAL:/a.mp3'), song('b'), song('LOCAL:/own.mp3')]
});
same(m.albums.map((a) => a.id), ['MPREa', 'LOCALALBUM:o']);
same(m.eps.map((a) => a.id), ['LOCALALBUM:e']);
same(m.songs.map((s) => s.video_id), ['a', 'b', 'c', 'LOCAL:/own.mp3']);
same(m.artists.map((a) => a.id), ['LOCALARTIST:ana', 'UCBeto']);
same(leadArtist(m.songs), 'UCAna');
same(leadArtist([]), undefined);
console.log('localshelves ok');
