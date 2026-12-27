// Where the big player's title and artists lead: the album, and each artist's page. Most rows bring
// both ids. Some don't (a mix, a card, a request), so what is missing is asked once per song while
// the player is open, and a click before the answer waits for it. Nothing found: the search page,
// as Aura for Android does, so the names always lead somewhere.
import { SvelteMap } from 'svelte/reactivity';
import { goto } from '$app/navigation';
import * as api from './api';
import { linked, sameName } from './songlinks';
import { artistPageHref, ownLinks } from './ownlinks';
import { playback } from './player.svelte';

const found = new SvelteMap<string, api.SongItem | null>();
const asking = new Map<string, Promise<api.SongItem | null>>();

/** The song as YouTube Music files it. `null` when it has none, and a failure is asked again. */
function lookUp(id: string): Promise<api.SongItem | null> {
	if (found.has(id)) return Promise.resolve(found.get(id)!);
	let ask = asking.get(id);
	if (!ask) {
		ask = api
			.song(id)
			.then(
				(song) => (found.set(id, song), song),
				() => null
			)
			.finally(() => asking.delete(id));
		asking.set(id, ask);
	}
	return ask;
}

const searchHref = (...words: string[]) =>
	`/search?q=${encodeURIComponent(words.filter(Boolean).join(' '))}`;
const search = (...words: string[]) => goto(searchHref(...words));

/** The page of a song's artist, or the search page for `name` when its row links to none. */
export async function artistPage(song: api.SongItem | null, name: string): Promise<string> {
	const row = song && (song.artist_id || linked(song.artist_runs)) ? song : null;
	const more = row ?? (song && (await lookUp(song.video_id)));
	let id = more?.artist_id ?? linked(more?.artist_runs)?.find((r) => r.id)?.id;
	if (!id) {
		const cards = await api.searchCards(name, 'artists').catch(() => []);
		id = cards.find((c) => sameName(c.title, name))?.id;
	}
	return id ? artistPageHref(id) : searchHref(name);
}

/** The page of a song's album, or the search page for `words` when it has none. */
export async function albumPage(song: api.SongItem | null, ...words: string[]): Promise<string> {
	const id = song?.album_id ?? (song && (await lookUp(song.video_id))?.album_id);
	return id ? `/album/${encodeURIComponent(id)}` : searchHref(...words);
}

/** For a component that shows the song playing. `ahead`: ask before the click what is missing. */
export function songLinks(ahead = true) {
	const now = $derived(playback.now);
	// A broadcast is not a song, and an episode has a show instead of an album.
	const song = $derived(!!now && !now.live && !now.isEpisode);
	const own = $derived(song && api.isLocalId(now!.videoId));
	const online = $derived(song && !api.isLocalId(now!.videoId));
	const row = $derived.by(() => {
		const cur = playback.queue.items[playback.queue.currentIndex];
		return cur?.video_id === now?.videoId ? cur : undefined;
	});
	const more = $derived(online ? found.get(now!.videoId) : undefined);
	/** Of one of the user's own songs, which carries no ids. */
	let mine = $state.raw<{ id: string; links: api.OwnLinks } | null>(null);
	const kept = $derived(own && mine?.id === now!.videoId ? mine.links : undefined);
	const albumId = $derived(
		online ? (row?.album_id ?? more?.album_id) : (kept?.albumId ?? undefined)
	);
	const runs = $derived(
		linked(now?.artistRuns) ?? linked(more?.artist_runs) ?? linked(kept?.artistRuns)
	);

	$effect(() => {
		if (ahead && online && !(albumId && runs)) void lookUp(now!.videoId);
	});
	$effect(() => {
		if (!own) return;
		const id = now!.videoId;
		void ownLinks(id).then((links) => links && (mine = { id, links }));
	});

	return {
		get runs() {
			return runs;
		},
		get albumId() {
			return albumId;
		},
		/** Whether the title leads anywhere. */
		get song() {
			return song;
		},
		async openAlbum() {
			if (!now) return;
			const { videoId, title, artists } = now;
			const id = albumId ?? (online ? (await lookUp(videoId))?.album_id : undefined);
			// The song changed while it was asked: the click was for the other one.
			if (playback.now?.videoId !== videoId) return;
			await (id ? goto(`/album/${encodeURIComponent(id)}`) : search(title, artists));
		},
		/** The whole artist line, when no name in it carries a link. */
		async openArtists() {
			if (!now) return;
			const { videoId, artists, artistId } = now;
			let id = artistId;
			if (!id && online) id = linked((await lookUp(videoId))?.artist_runs)?.find((r) => r.id)?.id;
			if (!id) {
				const cards = await api.searchCards(artists, 'artists').catch(() => []);
				id = cards.find((c) => sameName(c.title, artists))?.id;
			}
			if (playback.now?.videoId !== videoId) return;
			await (id ? goto(artistPageHref(id)) : search(artists));
		}
	};
}
