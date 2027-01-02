// What the search field and the Ctrl+K palette offer while a search is typed: the searches made on
// this computer at once, then YouTube Music's completions and matching rows when they come. When it
// is slow or refuses, the words come from YouTube's own search box.
import { SvelteMap } from 'svelte/reactivity';
import * as api from './api';
import type { ArtistPage, BrowseItem, SearchSuggestions, SuggestionPicture } from './api';
import { artistPage } from './browse';
import { searchesLike, searchKey } from './personal';
import { personal } from './player.svelte';
import { stageArtist } from './searchstage';

type Query = SearchSuggestions['queries'][number];

/** Long enough to skip the letters of a fast typist. */
const PAUSE_MS = 120;
/** YouTube Music answers in a fraction of this. */
const SLOW_MS = 600;
/** Pictures are looked up once the typing pauses. */
const PICTURES_MS = 300;
/** Rows in all, and the completions there is always room for. */
const ROWS = 10;
const LEAST_QUERIES = 5;

/** By what the row says. `null`: nothing to show. */
const pictures = new SvelteMap<string, SuggestionPicture | null>();

export class Typeahead {
	items = $state.raw<BrowseItem[]>([]);
	queries = $state.raw<Query[]>([]);
	/** Nobody has answered for the text in the field. */
	loading = $state(false);
	/** The page of whose music the best match is, once here. */
	page = $state.raw<ArtistPage | null>(null);
	pageLoading = $state(false);

	#withPage: boolean;
	#artist: string | undefined;
	#pageTimer: ReturnType<typeof setTimeout> | undefined;
	#text = '';
	#timers: ReturnType<typeof setTimeout>[] = [];

	/** `withPage`: also look up `page`, for a list that lays it out. */
	constructor(withPage = false) {
		this.#withPage = withPage;
	}

	/** The rows of the letters before stay until the new ones come, so the list does not blink. */
	type(raw: string) {
		const text = raw.trim();
		if (text === this.#text) return;
		this.#stop();
		this.#text = text;
		if (!text) return this.clear();
		this.loading = true;
		const own = searchesLike(personal, text).map((q) => ({ text: q, history: true }));
		this.#show(own, [], text);
		void api
			.searchPredictions(text)
			.then((found) => {
				if (this.#text === text && this.loading) this.#show(own, found.queries, text);
			})
			.catch(() => {});
		this.#timers.push(setTimeout(() => void this.#ask(text, own), PAUSE_MS));
	}

	async #ask(text: string, own: Query[]) {
		const now = () => this.#text === text;
		let answered = false;
		let words: Promise<void> | undefined;
		const askForWords = () =>
			(words ??= api
				.searchCompletions(text)
				.then((found) => {
					if (!now() || answered) return;
					this.items = [];
					this.#forget();
					this.#show(own, found.queries, text);
					this.loading = false;
				})
				.catch(() => {}));
		const slow = setTimeout(askForWords, SLOW_MS);
		this.#timers.push(slow);
		try {
			const found = await api.searchSuggestions(text);
			if (!now()) return;
			if (found.items.length || found.queries.length) {
				answered = true;
				this.items = found.items;
				this.#show(own, found.queries, text);
				this.#lookUp();
			}
		} catch {
			// The words are asked for below.
		}
		clearTimeout(slow);
		if (!now()) return;
		if (!answered) {
			this.items = [];
			this.#forget();
			await askForWords();
		}
		if (now()) this.loading = false;
	}

	#show(own: Query[], more: Query[], text: string) {
		this.queries = merged(own, more, text).slice(
			0,
			Math.max(ROWS - this.items.length, LEAST_QUERIES)
		);
		for (const item of this.items) {
			const key = searchKey(item.title);
			if (item.thumbnail && !pictures.get(key))
				pictures.set(key, { url: item.thumbnail, artist: item.kind === 'artist' });
		}
		this.#timers.push(setTimeout(() => this.#picture(text), PICTURES_MS));
	}

	/** Once the best match settles; the same artist a letter later keeps the page. */
	#lookUp() {
		if (!this.#withPage) return;
		const id = stageArtist(this.items);
		if (id === this.#artist) return;
		this.#forget();
		if (!id) return;
		this.#artist = id;
		this.pageLoading = true;
		this.#pageTimer = setTimeout(async () => {
			const page = await artistPage(id);
			if (this.#artist !== id) return;
			this.page = page;
			this.pageLoading = false;
		}, PICTURES_MS);
	}

	#picture(text: string) {
		if (this.#text !== text) return;
		for (const q of this.queries) {
			const key = searchKey(q.text);
			if (pictures.has(key)) continue;
			// Taken at once, so the next letter does not ask again.
			pictures.set(key, null);
			api
				.suggestionPicture(key)
				.then((found) => (found ? pictures.set(key, found) : undefined))
				.catch(() => pictures.delete(key));
		}
	}

	/** The photo or cover of what a completion names, once known. */
	picture(q: Query): SuggestionPicture | null {
		return pictures.get(searchKey(q.text)) ?? null;
	}

	#stop() {
		this.#timers.forEach(clearTimeout);
		this.#timers = [];
	}

	clear() {
		this.#stop();
		this.#text = '';
		this.items = [];
		this.queries = [];
		this.loading = false;
		this.#forget();
	}

	#forget() {
		clearTimeout(this.#pageTimer);
		this.#artist = undefined;
		this.page = null;
		this.pageLoading = false;
	}
}

/** `own` first, each search once. What is already typed out is the "All results" row. */
function merged(own: Query[], more: Query[], text: string): Query[] {
	const seen = new Set([searchKey(text)]);
	return [...own, ...more].filter((q) => {
		const key = searchKey(q.text);
		return !seen.has(key) && !!seen.add(key);
	});
}
