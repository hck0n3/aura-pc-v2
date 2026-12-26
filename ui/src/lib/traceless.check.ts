// Self-check for `traceless.ts`:
//
//     node --experimental-strip-types ui/src/lib/traceless.check.ts
import type { BrowseItem, HiddenItem, SongItem } from './api';
import { Traces } from './traceless.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}

const mark = (kind: HiddenItem['kind'], id: string, title: string | null = null): HiddenItem => ({
	kind,
	id,
	title,
	subtitle: null,
	thumbnail: null
});
const song = (artists: string, more: Partial<SongItem> = {}) =>
	({ video_id: 'v', title: 't', artists, ...more }) as SongItem;
const card = (kind: BrowseItem['kind'], id: string, title: string, subtitle?: string) =>
	({ kind, id, title, subtitle }) as BrowseItem;

const h = new Traces([
	mark('artist', 'UCfoo', 'Foo'),
	mark('artist', 'Solo Nombre', 'Solo Nombre'),
	mark('artist', 'UCunnamed'),
	mark('album', 'MPREx'),
	mark('playlist', 'VLPL1'),
	mark('song', 'disliked'),
	mark('soft_artist', 'less of', 'Less Of')
]);

ok(h.song(song('Otro', { artist_runs: [{ text: 'Otro', id: 'UCfoo' }] })), 'an artist by its link');
ok(h.song(song('foo ')), 'an artist by its name');
ok(h.song(song('Bar & Foo')) && h.song(song('Bar, Baz y FOO')), 'a guest in a line with no links');
ok(h.song(song('Bar', { artist_runs: [{ text: 'Bar', id: 'UCbar' }, { text: 'Foo' }] })), 'a guest in the links');
ok(h.song(song('Solo Nombre')), 'one known only by name');
ok(!h.song(song('Foo Fighters')) && !h.song(song('Bar & Food')), 'a name inside another is another');
ok(h.song(song('Bar', { album_id: 'MPREx' })), 'a song of a hidden album');
ok(!h.song(song('Bar', { video_id: 'disliked' })), 'a disliked song stays in the lists');
ok(!h.song(song('Less Of')), 'less of this is not hidden');

ok(h.card(card('artist', 'UCfoo', 'New name')) && h.card(card('artist', 'UC2', 'FOO')), 'artist cards');
ok(h.card(card('album', 'MPREx', 'A')), 'an album card');
ok(h.card(card('album', 'MPRE2', 'A', 'Album • Foo • 2024')), 'an album by a hidden artist');
ok(h.card(card('album', 'MPRE2', 'A', 'Bar & Foo · Sencillo · 4 dic')), 'a release of the radar');
ok(!h.card(card('album', 'MPRE2', 'Foo', 'Album • Bar • 2024')), 'a title is no artist');
ok(h.card(card('playlist', 'PL1', 'P')) && !h.card(card('playlist', 'VLPL2', 'Foo', 'Foo • 9')), 'playlists by id only');

const list = [song('Bar'), song('Baz')];
ok(h.without(list) === list, 'nothing to hide gives the same list');
ok(h.without([song('Foo'), ...list]).length === 2, 'the hidden one goes');
ok(new Traces([mark('song', 'a')]).empty && !h.empty, 'only what hides counts');
console.log('ok');
