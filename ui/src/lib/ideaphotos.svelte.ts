// The photo of each idea of "Ask for music": an artist of its moment, someone the listener plays when
// there is one. Looked for once a day and per idea, without searching, and never two ideas with the
// same artist. An idea that finds none keeps its colour.
import * as api from './api';
import { artistPage } from './browse';
import { isGuest } from './guest';
import { dayKey } from './homehero';
import { auth } from './player.svelte';
import { topArtists } from './playlistfacts';
import { categoryOf, facesOf, type Idea } from './request';
import { regionHints, shelfPlaylists } from './toppicks';
import type { TranslationKey } from './i18n.svelte';

interface Photo {
	/** The artist's channel. */
	id: string;
	url: string;
}

const KEY = isGuest ? 'request_photos:guest' : 'request_photos';
const AT_ONCE = 3;
/** Playlists and artists tried before an idea goes without. */
const TRIES = 2;

const stamp = () => `${dayKey()}:${auth.account?.channelId ?? ''}`;
let of = '';
export const photos = $state<{ of: Partial<Record<TranslationKey, Photo>> }>({ of: {} });

function recall() {
	if (of === stamp()) return;
	of = stamp();
	photos.of = {};
	try {
		const saved = JSON.parse(localStorage.getItem(KEY) ?? 'null');
		if (saved?.stamp === of) photos.of = saved.value;
	} catch {
		// Not there, or not ours: looked for again.
	}
}

/** An artist's photo, wide. */
export async function photoOfArtist(id: string | undefined): Promise<string | undefined> {
	return (id && (await artistPage(id))?.thumbnail) || undefined;
}

async function find(key: TranslationKey, played: string[], taken: Set<string>): Promise<Photo | null> {
	const category = categoryOf(key);
	if (!category) return null;
	const shelves = await api.getMoodShelves(category.params);
	const lists = shelfPlaylists(category.words ?? [], shelves, regionHints(navigator.language));
	for (const list of lists.slice(0, TRIES)) {
		const page = await api.getPlaylist(list.id).catch(() => null);
		const artists = facesOf(topArtists(page?.items ?? []), played).filter((a) => !taken.has(a.id));
		for (const { id } of artists.slice(0, TRIES)) {
			// Another idea may have taken them while this one waited.
			if (taken.has(id)) continue;
			taken.add(id);
			const url = await photoOfArtist(id);
			if (url) return { id, url };
		}
	}
	return null;
}

/** Look for the photos these ideas do not have yet. `singer`: whose photo is on the page already.
 *  Answers with what stops it. */
export function findPhotos(ideas: Idea[], singer?: string): () => void {
	recall();
	const mine = of;
	let stopped = false;
	const left = ideas.map((i) => i.key).filter((k) => categoryOf(k) && !photos.of[k]);
	const taken = new Set(Object.values(photos.of).map((p) => p.id));
	if (singer) taken.add(singer);
	const played = left.length ? api.homeTaste().catch(() => []) : Promise.resolve([]);
	const work = async () => {
		const ids = (await played).map((a) => a.id);
		for (let key = left.shift(); key && !stopped; key = left.shift()) {
			const photo = await find(key, ids, taken).catch(() => null);
			if (!photo || mine !== of) continue;
			photos.of[key] = photo;
			localStorage.setItem(KEY, JSON.stringify({ stamp: of, value: photos.of }));
		}
	};
	for (let i = 0; i < AT_ONCE; i++) void work();
	return () => (stopped = true);
}
