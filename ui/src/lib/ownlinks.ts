// The artists and the album of a song of the user's own. Its row carries no ids, so they are asked
// for once, when someone goes to use them.
import { goto } from '$app/navigation';
import * as api from './api';
import { artistHref } from './podcasts';

const asked = new Map<string, Promise<api.OwnLinks | null>>();

export function ownLinks(id: string): Promise<api.OwnLinks | null> {
	let ask = asked.get(id);
	if (!ask) {
		ask = api.ownLinks(id).catch(() => null);
		// ponytail: emptied whole. A collection read again can have other names.
		if (asked.size > 500) asked.clear();
		asked.set(id, ask);
	}
	return ask;
}
api.onLocalChanged(() => asked.clear());

/** The page an artist's id leads to: the user's own artists open on the album route. */
export const artistPageHref = (id: string): string =>
	id.startsWith(api.LOCAL_ARTIST_PREFIX) ? `/album/${encodeURIComponent(id)}` : artistHref(id);

export async function openOwnArtist(id: string): Promise<void> {
	const lead = (await ownLinks(id))?.artistRuns.find((r) => r.id)?.id;
	if (lead) await goto(artistPageHref(lead));
}

export async function openOwnAlbum(id: string): Promise<void> {
	const album = (await ownLinks(id))?.albumId;
	if (album) await goto(`/album/${encodeURIComponent(album)}`);
}
