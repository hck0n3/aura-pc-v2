// «Dislike», «Not interested» and «Less of this»: what is hidden, and asking before hiding it. The
// lists and everything these do live in Rust (state/likes.rs); this only shows and asks.

import * as api from './api';
import type {
	BrowseItem,
	HiddenItem,
	HiddenKind,
	ListeningStats,
	Recap,
	SongItem
} from './api';
import { t, type TranslationKey } from './i18n.svelte';
import { ratingOf, setRating, toast } from './player.svelte';
import { Traces } from './traceless';

export const hidden = $state({ items: [] as HiddenItem[] });

export const loadHidden = () =>
	api
		.hiddenItems()
		.then((items) => (hidden.items = items))
		.catch(() => {});

const ids = $derived(new Set(hidden.items.map((i) => `${i.kind}:${i.id}`)));

/** By id, or by name for an artist whose row links no channel. */
export function isHidden(kind: HiddenKind, id: string | undefined, name?: string): boolean {
	if (id && ids.has(`${kind}:${id}`)) return true;
	return kind === 'artist' && !!name && ids.has(`artist:${name}`);
}

const traces = $derived(new Traces(hidden.items));
/** The list without what is marked «Not interested». Every list goes through here, except a search
 *  and the page of the hidden thing itself. Read it in a `$derived`, so hiding and taking back show at once. */
export const seen = <T extends SongItem | BrowseItem>(items: T[]): T[] => traces.without(items);
/** `seen` for an artist that is neither a card nor a song. */
export const hiddenArtist = (id: string | null | undefined, name: string | null | undefined): boolean =>
	traces.artist(id, name);

/** The stats' lists without what is hidden. The totals stay: they name nobody. */
export const withoutHidden = <T extends Pick<ListeningStats, 'topSongs' | 'topArtists' | 'topAlbums'>>(
	stats: T
): T => ({
	...stats,
	topSongs: stats.topSongs.filter((s) => !traces.song(s.song)),
	topArtists: stats.topArtists.filter((a) => !traces.artist(a.id, a.name)),
	topAlbums: stats.topAlbums.filter(
		(a) => !traces.card({ kind: 'album', id: a.id, title: a.title, subtitle: a.artist })
	)
});
export function recapWithoutHidden(recap: Recap): Recap {
	const { topNewArtist: fresh, firstSong: first } = recap;
	return {
		...withoutHidden(recap),
		topNewArtist: fresh && !traces.artist(fresh.id, fresh.name) ? fresh : null,
		firstSong: first && !traces.song(first[0]) ? first : null
	};
}

export interface ArtistRef {
	id?: string;
	name: string;
}

/** What the dialog is asking: what to do with a song, or whether to really hide an artist. */
export const asking = $state({
	song: null as SongItem | null,
	artist: null as (ArtistRef & { likes: number }) | null
});

/** The first artist of a song. Id and name from the same run: pairing the first run's text with
 *  `artist_id` would name the wrong channel on "Unlinked & Linked". */
export function artistOf(song: SongItem): ArtistRef | null {
	const first = song.artist_runs?.[0];
	if (first) return { id: first.id ?? undefined, name: first.text };
	return song.artists?.trim() ? { id: song.artist_id, name: song.artists } : null;
}

/** The dislike button: undoes a dislike, or asks which of the two is meant. */
export function askDislike(song: SongItem): void {
	if (ratingOf(song) === 'dislike') void rateAs(song, 'indifferent');
	else asking.song = song;
}

export async function rateAs(song: SongItem, rating: 'dislike' | 'indifferent') {
	try {
		await setRating(song, rating);
		toast.success(t(rating === 'dislike' ? 'toasts.disliked' : 'hidden.undone'));
	} catch (e) {
		toast.error(String(e));
	}
}

/** «Not interested» on an artist: says first what it takes away. */
export async function askHideArtist(artist: ArtistRef): Promise<void> {
	const likes = await api.likesOfArtist(artist.id, artist.name).catch(() => 0);
	asking.artist = { ...artist, likes };
}

export async function hideArtist(artist: ArtistRef): Promise<void> {
	try {
		await api.blockArtist(artist.id, artist.name);
		toast(t('hidden.artist_done'));
	} catch (e) {
		toast.error(String(e));
	}
}

export async function hideItem(kind: 'album' | 'playlist', id: string, name: api.HiddenName) {
	try {
		await api.hideItem(kind, id, name);
		toast.info(t('hidden.done'), {
			label: t('hidden.undo'),
			run: () => void unhide(kind, id)
		});
	} catch (e) {
		toast.error(String(e));
	}
}

export async function unhide(kind: HiddenKind, id: string): Promise<void> {
	try {
		await api.unhideItem(kind, id);
		toast.success(t('hidden.undone'));
	} catch (e) {
		toast.error(String(e));
	}
}

/** «Less of this»: the song stays where it is; songs like it and by its artist come up less. */
export async function lessOf(song: SongItem): Promise<void> {
	try {
		const marked = await api.lessOfSong(song);
		const said = marked.artistName
			? t('hidden.less_artist', { artist: marked.artistName })
			: t('hidden.less_generic');
		// Both were marked already: there is nothing this tap can take back.
		if (!marked.song && !marked.artist) return toast(said);
		toast.info(said, {
			label: t('hidden.undo'),
			run: () => {
				if (marked.song) void api.unhideItem('soft_song', marked.song);
				if (marked.artist) void api.unhideItem('soft_artist', marked.artist);
			}
		});
	} catch (e) {
		toast.error(String(e));
	}
}

/** Notices Rust sends as a code, in the user's language. Any other is already a sentence. */
const NOTICES: Record<string, TranslationKey> = {
	smart_queue_style_ran_out: 'hidden.notices.style_ran_out',
	smart_queue_no_new_songs: 'hidden.notices.no_new_songs',
	not_recommended_blocked: 'hidden.notices.artist_hidden',
	account_push_gave_up: 'hidden.notices.account_not_told'
};

export const noticeText = (msg: string): string => (NOTICES[msg] ? t(NOTICES[msg]) : msg);

const REASONS: Record<api.QueueReason['kind'], TranslationKey> = {
	chain_song: 'hidden.reasons.chain_song',
	chain_artist: 'hidden.reasons.chain_artist',
	hour_artist: 'hidden.reasons.hour_artist',
	liked_artist: 'hidden.reasons.liked_artist',
	discover: 'hidden.reasons.discover',
	similar: 'hidden.reasons.similar'
};

export const reasonText = (reason: api.QueueReason | undefined): string | undefined =>
	reason && t(REASONS[reason.kind], { artist: reason.artist ?? '' });
