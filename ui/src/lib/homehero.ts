// "Tu sonido de hoy": whose photo heads Home today and what its play button starts. Pure, so
// `homehero.check.ts` can pin it. The rules are Aura Android's (`AuraHomeHero.kt`), so the same
// listening gives the same kind of day on both.
import type { SongItem } from './api';

/** A row of `home_taste` (taste.rs): someone played a lot in the last four weeks. */
export interface TasteArtist {
	id: string;
	name: string;
	plays: number;
	/** Their most played songs, most first. */
	songs: SongItem[];
}

/** The local calendar day, for anything chosen once a day. */
export const dayKey = (d = new Date()): string =>
	`${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;

/** The same day as a number that goes up by one at each local midnight. */
export const epochDay = (d = new Date()): number =>
	Math.floor(Date.UTC(d.getFullYear(), d.getMonth(), d.getDate()) / 86_400_000);

/** `list` starting at the day's turn: the first is today's, the rest stand in if it has no photo. */
export function fromToday<T>(list: T[], day: number): T[] {
	if (!list.length) return [];
	const at = ((day % list.length) + list.length) % list.length;
	return [...list.slice(at), ...list.slice(0, at)];
}

/** Letters and digits only, so "Beyoncé" in one place and "BEYONCÉ " in another are one artist. */
export const nameKey = (name: string): string =>
	name.toLowerCase().replace(/[^\p{L}\p{N}]/gu, '');

/** Whether `song` is by the artist, by channel where the credit links one, else by name. */
export function isBy(song: SongItem, artist: { id: string; name: string }): boolean {
	const runs = song.artist_runs ?? [];
	if (song.artist_id === artist.id || runs.some((r) => r.id === artist.id)) return true;
	const key = nameKey(artist.name);
	if (!key) return false;
	const names = runs.length ? runs.map((r) => r.text) : song.artists.split(/,|&| y /);
	return names.some((n) => nameKey(n) === key);
}

export function dedupe(songs: SongItem[]): SongItem[] {
	const seen = new Set<string>();
	return songs.filter((s) => !seen.has(s.video_id) && !!seen.add(s.video_id));
}

/** The day's artist first (theirs in Quick picks, else what is played most), then Quick picks. */
export function dayQueue(artist: TasteArtist | null, quick: SongItem[]): SongItem[] {
	if (!artist) return dedupe(quick);
	const own = quick.filter((s) => isBy(s, artist));
	return dedupe([...(own.length ? own : artist.songs), ...quick]);
}

/** The song whose album's cover may move behind the day: one the artist heads, since a song they only
 *  guest on would put somebody else over their photo; with no artist, the first of Quick picks, which
 *  is the cover shown. */
export function dayLead(artist: TasteArtist | null, quick: SongItem[]): SongItem | undefined {
	const queue = dayQueue(artist, quick);
	if (!artist) return queue[0];
	const key = nameKey(artist.name);
	return queue.find((s) => {
		const head = s.artist_runs?.[0];
		if (head?.id) return head.id === artist.id;
		return !!key && nameKey(head?.text ?? s.artists.split(/,|&| y /)[0]) === key;
	});
}

/** Android's play badge: a circle whose edge dips in and out `lobes` times. Path in a 100 box. */
export function scallop(lobes = 9, dip = 0.12, steps = 180): string {
	let d = '';
	for (let i = 0; i < steps; i++) {
		const a = (i / steps) * Math.PI * 2 - Math.PI / 2;
		const r = 50 * (1 - (dip / 2) * (1 - Math.cos(lobes * (a + Math.PI / 2))));
		d += `${i ? 'L' : 'M'}${(50 + r * Math.cos(a)).toFixed(2)} ${(50 + r * Math.sin(a)).toFixed(2)}`;
	}
	return `${d}Z`;
}
