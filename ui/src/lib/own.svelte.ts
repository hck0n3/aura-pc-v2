// The user's own music on screen: this disk's (Library's Local tab) and their clouds' (Cloud). The
// collection stays in Rust (`own.rs`); here is where the user is in it, and the rows being looked at.
import * as api from './api';
import type { OwnAsk, OwnLine, OwnOverview, OwnSource, OwnView } from './api';
import { currentLocale, t } from './i18n.svelte';
import { openPlayer, toast } from './player.svelte';

const PAGE = 100;
/** Pages kept of a list: enough to go back and forth, and never a quarter of a million rows. */
const KEEP = 24;
const AT_ONCE = 2;
const WHILE_TYPING = 120;

/** One list, however long: how many rows it has, and those near what is on screen. */
export class OwnList {
	total = $state(0);
	secs = $state(0);
	size = $state(0);
	letters = $state.raw<[string, number][]>([]);
	/** Something was answered, so `total` can be believed. */
	ready = $state(false);
	failed = $state('');
	#pages = $state.raw(new Map<number, OwnLine[]>());
	#token = 0;
	#key = '';
	#ask: OwnAsk | null = null;
	#turn = 0;
	#want: [number, number] = [0, 0];
	#asking = new Set<number>();

	at(i: number): OwnLine | undefined {
		return this.#pages.get(Math.floor(i / PAGE))?.[i % PAGE];
	}

	/** Make it the list of `ask`. The rows there are stay until the new ones come. */
	async ask(ask: OwnAsk, again = false): Promise<void> {
		const key = JSON.stringify(ask);
		if (key === this.#key && !again) return;
		const same = key === this.#key;
		this.#key = key;
		this.#ask = ask;
		const turn = ++this.#turn;
		if (!same) this.#want = [0, 0];
		try {
			const found = await api.ownFind(ask);
			if (turn !== this.#turn) return;
			const pages = new Map<number, OwnLine[]>();
			const last = Math.max(0, Math.ceil(found.total / PAGE) - 1);
			const first = Math.min(this.#want[0], last);
			const wanted = [...new Set([first, Math.min(this.#want[1], last)])];
			await Promise.all(
				wanted.map(async (p) => pages.set(p, await api.ownRows(found.token, p * PAGE, PAGE)))
			);
			if (turn !== this.#turn) return;
			this.#token = found.token;
			this.#asking.clear();
			this.#pages = pages;
			this.total = found.total;
			this.secs = found.secs;
			this.size = found.size;
			this.letters = found.letters;
			this.failed = '';
			this.ready = true;
			this.#fetch();
		} catch (e) {
			if (turn !== this.#turn) return;
			this.#key = '';
			this.failed = String(e);
			this.ready = true;
		}
	}

	/** Rows `from` to `to` are about to be seen. */
	want(from: number, to: number) {
		this.#want = [Math.floor(from / PAGE), Math.floor(Math.max(from, to - 1) / PAGE)];
		this.#fetch();
	}

	#fetch() {
		const token = this.#token;
		if (!token) return;
		const [from, to] = this.#want;
		for (let p = from; p <= to && this.#asking.size < AT_ONCE; p++) {
			if (this.#pages.has(p) || this.#asking.has(p) || p * PAGE >= this.total) continue;
			this.#asking.add(p);
			api
				.ownRows(token, p * PAGE, PAGE)
				.then((rows) => {
					if (token !== this.#token) return;
					const pages = new Map(this.#pages).set(p, rows);
					if (pages.size > KEEP) {
						const middle = (this.#want[0] + this.#want[1]) / 2;
						const far = [...pages.keys()].sort((a, b) => Math.abs(b - middle) - Math.abs(a - middle));
						for (const old of far.slice(0, pages.size - KEEP)) pages.delete(old);
					}
					this.#pages = pages;
					this.#asking.delete(p);
					this.#fetch();
				})
				.catch((e) => {
					if (token !== this.#token) return;
					this.#asking.delete(p);
					if (e === api.OWN_STALE && this.#ask) this.ask(this.#ask, true);
				});
		}
	}

	/** Play it whole, from row `index` or as the buttons do. */
	async play(index: number | null, shuffle: boolean, name: string) {
		openPlayer();
		try {
			await api.ownPlay(this.#token, index, shuffle, name);
		} catch (e) {
			if (e !== api.OWN_STALE || !this.#ask) return void toast.error(String(e));
			// Its answer was let go: the same list again, and the same row of it.
			await this.ask(this.#ask, true);
			api.ownPlay(this.#token, index, shuffle, name).catch((e) => toast.error(String(e)));
		}
	}
}

/** What a list is narrowed to: a genre, a year, the best sound, or a folder. */
export interface OwnPlace {
	name: string;
	genre?: string;
	year?: number;
	hires?: boolean;
	folder?: string;
}

type Sorting = { by: api.OwnSort; desc: boolean };
const SORTS: Record<OwnView, Sorting> = {
	songs: { by: 'name', desc: false },
	albums: { by: 'name', desc: false },
	artists: { by: 'name', desc: false },
	genres: { by: 'songs', desc: true },
	years: { by: 'name', desc: true },
	folders: { by: 'name', desc: false },
	playlists: { by: 'name', desc: false }
};
/** The orders each view can be put in. A big one first is what one wants of the sizes and dates. */
export const ORDERS: Partial<Record<OwnView, api.OwnSort[]>> = {
	songs: ['name', 'artist', 'album', 'year', 'added', 'quality', 'duration', 'size'],
	albums: ['name', 'artist', 'year', 'added', 'songs', 'size'],
	artists: ['name', 'songs', 'added', 'size'],
	genres: ['name', 'songs', 'size'],
	years: ['name', 'songs', 'size']
};
const BIG_FIRST: api.OwnSort[] = ['year', 'added', 'quality', 'duration', 'size', 'songs'];

/** One collection and where the user is in it. Kept while the app runs, so coming back from an album
 *  lands on the same row. */
class OwnMusic {
	overview = $state.raw<OwnOverview | null>(null);
	view = $state<OwnView>('songs');
	place = $state.raw<OwnPlace | null>(null);
	query = $state('');
	hires = $state(false);
	kind = $state<api.OwnKind | undefined>();
	genre = $state.raw<{ id: string; name: string } | undefined>();
	year = $state<number | undefined>();
	#sorts = $state<Record<OwnView, Sorting>>(structuredClone(SORTS));
	songs = new OwnList();
	cards = new OwnList();
	/** Of what the search or the place leaves, by view. */
	counts = $state.raw<Partial<Record<OwnView, number>> | null>(null);
	/** Set by what changes the collection. */
	#stale = $state(0);
	#seen = 0;
	#typed: ReturnType<typeof setTimeout> | undefined;

	constructor(
		readonly source: OwnSource,
		/** What the page opens on. */
		readonly home: OwnView
	) {
		this.view = home;
	}

	get sort(): Sorting {
		return this.#sorts[this.view];
	}

	/** The same one twice turns it around. */
	sortBy(by: api.OwnSort) {
		const now = this.sort;
		const desc = now.by === by ? !now.desc : BIG_FIRST.includes(by);
		this.#sorts[this.view] = { by, desc };
	}

	get filters(): number {
		return (
			Number(this.hires) + Number(!!this.genre) + Number(!!this.year) + Number(!!this.kind)
		);
	}
	clearFilters() {
		this.hires = false;
		this.kind = undefined;
		this.genre = undefined;
		this.year = undefined;
	}

	/** Everything, as one of the ways in shows it. */
	show(view: OwnView) {
		this.view = view;
		this.place = null;
		this.clearFilters();
	}
	/** Into a genre, a year, a folder. */
	enter(place: OwnPlace) {
		this.place = place;
		this.query = '';
		this.clearFilters();
		this.view = place.folder ? 'folders' : 'songs';
	}

	#asking(view: OwnView): OwnAsk {
		const { by, desc } = this.#sorts[view];
		const { place } = this;
		return {
			source: this.source,
			view,
			query: this.query.trim() || undefined,
			genre: this.genre?.id ?? place?.genre,
			year: this.year ?? place?.year,
			folder: place?.folder,
			hires: this.hires || place?.hires || undefined,
			kind: view === 'albums' ? this.kind : undefined,
			sort: by,
			desc
		};
	}

	/** The songs are on screen under this view: on their own, or below the folders inside one. */
	get withSongs(): boolean {
		return this.view === 'songs' || (this.view === 'folders' && !!this.place);
	}
	/** Some of it, not all. */
	get narrowed(): boolean {
		return !!this.query.trim() || !!this.place || this.filters > 0;
	}

	/** From an effect of the page: keeps the lists those of what is chosen. */
	follow() {
		const stale = this.#stale;
		const songs = this.withSongs ? this.#asking('songs') : null;
		const cards = this.view === 'songs' ? null : this.#asking(this.view);
		const others = this.narrowed ? (['songs', 'albums', 'artists'] as const) : null;
		const asks = others?.map((v) => ({ ...this.#asking(v), sort: undefined, desc: undefined }));
		const again = stale !== this.#seen;
		this.#seen = stale;
		clearTimeout(this.#typed);
		const run = () => {
			if (songs) this.songs.ask(songs, again);
			if (cards) this.cards.ask(cards, again);
			if (!asks) this.counts = null;
			else
				Promise.all(asks.map((a) => api.ownFind(a)))
					.then((found) => {
						if (this.#typed !== mine) return;
						this.counts = Object.fromEntries(others!.map((v, i) => [v, found[i].total]));
					})
					.catch(() => {});
		};
		const mine = (this.#typed = setTimeout(run, this.query && this.songs.ready ? WHILE_TYPING : 0));
	}

	/** All of the collection, or all of what it is narrowed to. */
	async playAll(shuffle: boolean, name: string, everything = false) {
		openPlayer();
		const ask = this.#asking('songs');
		const whole: OwnAsk = { source: this.source, view: 'songs', sort: ask.sort, desc: ask.desc };
		try {
			const { token } = await api.ownFind(everything ? whole : ask);
			await api.ownPlay(token, null, shuffle, name);
		} catch (e) {
			toast.error(String(e));
		}
	}

	async refresh() {
		this.#stale++;
		this.overview = await api.ownOverview(this.source).catch(() => this.overview);
	}
}

export const ownMusic: Record<OwnSource, OwnMusic> = {
	local: new OwnMusic('local', 'songs'),
	cloud: new OwnMusic('cloud', 'albums')
};
export type { OwnMusic };

/** The folders of this computer, and how far reading them has got. */
export const localFolders = $state({
	status: null as api.LocalStatus | null,
	progress: null as api.OwnProgress | null
});

export async function loadLocalFolders() {
	const status = await api.localStatus().catch(() => null);
	if (!status) return;
	localFolders.status = status;
	localFolders.progress = status.progress;
}
export async function changeLocalFolders(change: Promise<api.LocalStatus>): Promise<boolean> {
	try {
		localFolders.status = await change;
		return true;
	} catch (e) {
		toast.error(String(e));
		return false;
	}
}

/** Follow a collection while its tab is open. */
export function watchOwn(source: OwnSource): () => void {
	const music = ownMusic[source];
	music.refresh();
	const listening = [api.onOwnChanged((s) => s === source && music.refresh())];
	if (source === 'local') {
		loadLocalFolders();
		listening.push(
			// Downloads are part of it, and come and go on their own.
			api.onDownloadsChanged(() => later()),
			api.onOwnProgress((p) => {
				localFolders.progress = p;
				if (!p) loadLocalFolders();
			})
		);
	}
	let wait: ReturnType<typeof setTimeout> | undefined;
	const later = () => {
		clearTimeout(wait);
		wait = setTimeout(() => music.refresh(), 600);
	};
	return () => {
		clearTimeout(wait);
		listening.forEach((l) => l.then((stop) => stop()));
	};
}

// --- how the numbers read --------------------------------------------------------------------------

/** The app's language as this computer writes it: "250,600" in Honduras, "250.600" in Spain. */
const tag = () => {
	const { id } = currentLocale;
	const here = navigator.languages?.find((l) => l.startsWith(`${id}-`));
	// WebKitGTK does not say the country, and most of those who write Spanish are in America.
	return here ?? (id === 'es' ? 'es-419' : id.replace('_', '-'));
};
export const many = (n: number) => n.toLocaleString(tag());
/** "104 GB", "2.14 TB". */
export function bytes(n: number): string {
	const [unit, by] = n >= 1e12 ? ['TB', 1e12] : n >= 1e9 ? ['GB', 1e9] : ['MB', 1e6];
	const value = n / Number(by);
	const digits = unit === 'MB' ? 0 : value >= 100 ? 0 : value >= 10 ? 1 : 2;
	return `${Math.max(value, unit === 'MB' && n ? 1 : 0).toLocaleString(tag(), { maximumFractionDigits: digits })} ${unit}`;
}
/** "742 days", "13 hours". */
export function lasting(secs: number): string {
	const [unit, by] = secs >= 2 * 86400 ? ['day', 86400] : secs >= 7200 ? ['hour', 3600] : ['minute', 60];
	return new Intl.NumberFormat(tag(), {
		style: 'unit',
		unit: String(unit),
		unitDisplay: 'long',
		maximumFractionDigits: 0
	}).format(Math.max(1, Math.round(secs / Number(by))));
}
export const songsLine = (n: number) =>
	n === 1 ? t('library.songs_count_one') : t('library.songs_count', { count: many(n) });
