// What "See all" of a shelf opens (`/list`): all of it. YouTube Music's own list lacks some of what
// its shelf shows, and has nothing of what the other stores added to it.
import type { BrowseItem } from './api';

const shelves = new Map<string, BrowseItem[]>();
const keyOf = (id: string, params?: string | null) => `${id}:${params ?? ''}`;

/** The shelf whose "See all" is being opened. */
export function openedFrom(id: string, params: string | undefined, items: BrowseItem[]): void {
	shelves.set(keyOf(id, params), items);
}

/** `list` and what its shelf shows beyond it, which goes first as it does there. */
export function withShelf(list: BrowseItem[], id: string, params?: string | null): BrowseItem[] {
	const have = new Set(list.map((i) => i.id));
	const more = (shelves.get(keyOf(id, params)) ?? []).filter((i) => !have.has(i.id));
	return more.length ? [...more, ...list] : list;
}

/** A list that can be shown for what was asked. An empty one may be a failure to say: it is asked
 *  for again, and takes nobody's place. */
export const some = <T>(list: T[] | null | undefined): T[] | null => (list?.length ? list : null);
