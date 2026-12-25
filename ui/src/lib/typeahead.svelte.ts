// What the search field and the Ctrl+K palette offer while a search is typed: the searches made on
// this computer at once, then YouTube's completions and matching rows when they come. A lookup that
// fails or is slow leaves the first ones on screen.
import * as api from './api';
import type { BrowseItem, SearchSuggestions } from './api';
import { searchesLike, searchKey } from './personal';
import { personal } from './player.svelte';

type Query = SearchSuggestions['queries'][number];

/** Long enough to skip the letters of a fast typist. */
const PAUSE_MS = 120;

export class Typeahead {
	items = $state.raw<BrowseItem[]>([]);
	queries = $state.raw<Query[]>([]);
	/** YouTube has not answered for the text in the field. */
	loading = $state(false);

	#text = '';
	#timer: ReturnType<typeof setTimeout> | undefined;

	/** The rows of the letters before stay until the new ones come, so the list does not blink. */
	type(raw: string) {
		const text = raw.trim();
		if (text === this.#text) return;
		clearTimeout(this.#timer);
		this.#text = text;
		if (!text) return this.clear();
		this.loading = true;
		const own = searchesLike(personal, text).map((q) => ({ text: q, history: true }));
		this.queries = own;
		void api
			.searchPredictions(text)
			.then((found) => {
				if (this.#text === text && this.loading) this.queries = merged(own, found.queries, text);
			})
			.catch(() => {});
		this.#timer = setTimeout(() => void this.#ask(text, own), PAUSE_MS);
	}

	async #ask(text: string, own: Query[]) {
		try {
			const found = await api.searchSuggestions(text);
			if (this.#text !== text) return;
			this.items = found.items;
			this.queries = merged(own, found.queries, text);
		} catch {
			if (this.#text === text) this.items = [];
		} finally {
			if (this.#text === text) this.loading = false;
		}
	}

	clear() {
		clearTimeout(this.#timer);
		this.#text = '';
		this.items = [];
		this.queries = [];
		this.loading = false;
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
