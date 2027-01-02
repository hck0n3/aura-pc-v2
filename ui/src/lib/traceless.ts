// What was marked «Not interested» leaves no trace: every list the app draws goes through
// `Traces.without` before it is shown. The search is the exception, so it can still be found and
// taken back. A «Dislike» on a song is another thing and hides nothing here.
//
// Pure, for its check; `seen` in `hidden.svelte.ts` applies it to what is hidden now. The YouTube
// client and the queue do the same in Rust (`innertube::BlockList`).
import type { BrowseItem, HiddenItem, SongItem } from './api';

interface Run {
	id?: string | null;
	text: string;
}

const norm = (s: string) => s.trim().toLowerCase();
/** What stands between the names of a line that links none of them. */
const JOINT = /\s*[,&;]\s*|\s+(?:y|and|feat\.?|ft\.?)\s+/i;
/** "Album • Foo • 2024", and the radar's "Foo · Single". */
const DOT = /\s+[•·]\s+/;
const bare = (id: string) => (id.startsWith('VL') ? id.slice(2) : id);

export class Traces {
	#artists = new Set<string>();
	#names = new Set<string>();
	#albums = new Set<string>();
	#playlists = new Set<string>();

	constructor(hidden: HiddenItem[]) {
		for (const { kind, id, title } of hidden) {
			if (kind === 'album') this.#albums.add(id);
			else if (kind === 'playlist') this.#playlists.add(bare(id));
			else if (kind === 'artist') {
				this.#artists.add(id);
				// Without a link, the name is what it was kept under.
				this.#names.add(norm(id));
				if (title) this.#names.add(norm(title));
			}
		}
	}

	get empty(): boolean {
		return !this.#artists.size && !this.#albums.size && !this.#playlists.size;
	}

	/** An artist, by either: the id outlives a new name, the name a second channel. */
	artist(id: string | null | undefined, name: string | null | undefined): boolean {
		return (!!id && this.#artists.has(id)) || (!!name && this.#names.has(norm(name)));
	}

	/** An artist line: its links when it has them, or else its text, whole and name by name. */
	#line(runs: Run[] | undefined, text: string | undefined): boolean {
		if (runs?.length) return runs.some((r) => this.artist(r.id, r.text));
		if (!text || !this.#names.size) return false;
		return this.artist(null, text) || text.split(JOINT).some((name) => this.artist(null, name));
	}

	song(s: SongItem): boolean {
		return (
			(!!s.album_id && this.#albums.has(s.album_id)) ||
			this.artist(s.artist_id, null) ||
			this.#line(s.artist_runs, s.artists)
		);
	}

	card(c: BrowseItem): boolean {
		switch (c.kind) {
			case 'artist':
				return this.artist(c.id, c.title);
			case 'playlist':
				return this.#playlists.has(bare(c.id));
			case 'album':
				if (this.#albums.has(c.id)) return true;
				break;
			case 'song':
				if (c.albumId && this.#albums.has(c.albumId)) return true;
		}
		if (c.artistRuns?.length) return this.#line(c.artistRuns, undefined);
		return !!c.subtitle && c.subtitle.split(DOT).some((part) => this.#line(undefined, part));
	}

	/** The rest of the list; the very same one when nothing in it is hidden. */
	without<T extends SongItem | BrowseItem>(items: T[]): T[] {
		if (this.empty) return items;
		const kept = items.filter((i) => !('video_id' in i ? this.song(i) : this.card(i)));
		return kept.length === items.length ? items : kept;
	}
}
