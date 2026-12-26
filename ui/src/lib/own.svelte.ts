// The user's own music on screen: this disk's (Library's Local tab) and their clouds' (Cloud). The
// collection stays in Rust (`own.rs`); here is where the user is in it, and the rows being looked at.
import * as api from './api';
import type { OwnAsk, OwnLine, OwnOverview, OwnSong, OwnSource, OwnView } from './api';
import { currentLocale, t } from './i18n.svelte';
import { cloudError } from './cloud.svelte';
import { enqueue, openAddManyToPlaylist, openPlayer, toast } from './player.svelte';
import type { SelectionBar } from './selection.svelte';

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
			// Its answer was let go before its rows were asked for.
			if (e === api.OWN_STALE && !again) return void this.ask(ask, true);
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

	/** The first `most` rows, whether they are on screen or not. */
	async first(most: number): Promise<OwnLine[]> {
		const at = [];
		for (let i = 0; i < Math.min(most, this.total); i += PAGE) at.push(i);
		const pages = await Promise.all(at.map((i) => api.ownRows(this.#token, i, PAGE)));
		return pages.flat().slice(0, most);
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
	mark?: api.OwnMark;
	/** The order it opens in, and is asked for in, over the view's own. */
	sort?: api.OwnSort;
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
	songs: ['name', 'artist', 'album', 'year', 'added', 'plays', 'quality', 'duration', 'size'],
	albums: ['name', 'artist', 'year', 'added', 'songs', 'size'],
	artists: ['name', 'songs', 'added', 'size'],
	genres: ['name', 'songs', 'size'],
	years: ['name', 'songs', 'size']
};
const BIG_FIRST: api.OwnSort[] = ['year', 'added', 'quality', 'duration', 'size', 'songs', 'plays', 'heard'];

/** One collection and where the user is in it. Kept while the app runs, so coming back from an album
 *  lands on the same row. */
class OwnMusic {
	overview = $state.raw<OwnOverview | null>(null);
	view = $state<OwnView>('songs');
	place = $state.raw<OwnPlace | null>(null);
	query = $state('');
	hires = $state(false);
	lossless = $state(false);
	mark = $state<api.OwnMark | undefined>();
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

	#placeSort = $state<Sorting | null>(null);

	get sort(): Sorting {
		return this.#sortOf(this.view);
	}
	#sortOf(view: OwnView): Sorting {
		return (view === 'songs' && this.#placeSort) || this.#sorts[view];
	}

	/** The same one twice turns it around. */
	sortBy(by: api.OwnSort) {
		const now = this.sort;
		const desc = now.by === by ? !now.desc : BIG_FIRST.includes(by);
		if (this.view === 'songs' && this.#placeSort) this.#placeSort = { by, desc };
		else this.#sorts[this.view] = { by, desc };
	}

	get filters(): number {
		return (
			Number(this.hires) +
			Number(this.lossless) +
			Number(!!this.mark) +
			Number(!!this.genre) + Number(!!this.year) + Number(!!this.kind)
		);
	}
	clearFilters() {
		this.hires = false;
		this.lossless = false;
		this.mark = undefined;
		this.kind = undefined;
		this.genre = undefined;
		this.year = undefined;
	}

	/** Everything, as one of the ways in shows it. */
	show(view: OwnView, by?: api.OwnSort) {
		this.view = view;
		this.place = null;
		this.#placeSort = null;
		if (by) this.#sorts[view] = { by, desc: BIG_FIRST.includes(by) };
		this.clearFilters();
	}
	/** Into a genre, a year, a folder. */
	enter(place: OwnPlace) {
		this.place = place;
		this.query = '';
		this.clearFilters();
		this.#placeSort = place.sort ? { by: place.sort, desc: BIG_FIRST.includes(place.sort) } : null;
		this.view = place.folder ? 'folders' : 'songs';
	}

	#asking(view: OwnView): OwnAsk {
		const { by, desc } = this.#sortOf(view);
		const { place } = this;
		return {
			source: this.source,
			view,
			query: this.query.trim() || undefined,
			genre: this.genre?.id ?? place?.genre,
			year: this.year ?? place?.year,
			folder: place?.folder,
			hires: this.hires || place?.hires || undefined,
			lossless: this.lossless || undefined,
			mark: this.mark ?? place?.mark,
			kind: view === 'albums' ? this.kind : undefined,
			sort: by,
			desc
		};
	}

	/** The songs are on screen under this view: on their own, or below the folders inside one. */
	get withSongs(): boolean {
		return this.view === 'songs' || (this.view === 'folders' && !!this.place);
	}
	/** As it opens, with the shelves above the list. */
	get atHome(): boolean {
		return this.view === this.home && !this.narrowed;
	}
	/** Changes with the collection. */
	get stale(): number {
		return this.#stale;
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

	/** The songs on screen under this view, as the queue takes them. */
	get asked(): OwnAsk {
		return this.#asking('songs');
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

	/** Songs were liked or not any more: the lists by that are others, the collection is not. */
	remark() {
		clearTimeout(this.#marked);
		this.#marked = setTimeout(() => this.#stale++, 400);
	}
	#marked: ReturnType<typeof setTimeout> | undefined;

	async refresh() {
		this.#stale++;
		this.overview = await api.ownOverview(this.source).catch(() => this.overview);
	}
}

/** The ways back into a collection above its list, one at a time (`OwnShelf.svelte`). */
export interface OwnShelf {
	id: string;
	title: () => string;
	view: 'songs' | 'albums';
	mark?: api.OwnMark;
	sort: api.OwnSort;
	/** Covers side by side, or rows of songs. */
	covers?: boolean;
	cloudOnly?: boolean;
}
export const SHELVES: OwnShelf[] = [
	{ id: 'resume', title: () => t('own.resume'), view: 'songs', mark: 'played', sort: 'heard', covers: true },
	{ id: 'new-albums', title: () => t('own.new_albums'), view: 'albums', sort: 'added', covers: true },
	{ id: 'new-songs', title: () => t('own.new_songs'), view: 'songs', sort: 'added' },
	{ id: 'most', title: () => t('own.most_played'), view: 'songs', mark: 'played', sort: 'plays' },
	{ id: 'liked', title: () => t('own.liked'), view: 'songs', mark: 'liked', sort: 'added' },
	{ id: 'kept', title: () => t('own.kept'), view: 'songs', mark: 'kept', sort: 'added', cloudOnly: true }
];

/** The cloud songs on this computer, and how far bringing more has got. */
export const kept = $state({ status: null as api.OwnKept | null });

export async function keepOffline(which: api.OwnWhich) {
	try {
		const n = await api.ownKeep(which);
		if (n) toast.success(n === 1 ? t('downloads.started_one') : t('own.keeping', { count: many(n) }));
	} catch (e) {
		toast.error(String(e));
	}
}
export async function letGo(which: api.OwnWhich) {
	try {
		await api.ownLetGo(which);
		toast.success(t('own.let_go_done'));
	} catch (e) {
		toast.error(String(e));
	}
}
/** The songs a card of a list stands for. */
export function cardAsk(source: OwnSource, { item, year }: api.OwnCard, view?: OwnView): OwnAsk {
	const ask: OwnAsk = { source, view: 'songs', sort: 'album' };
	if (view === 'genres') ask.genre = item.id;
	else if (view === 'years') ask.year = year || Number(item.title);
	else if (view === 'folders') Object.assign(ask, { folder: item.id, sort: 'name' });
	else if (item.kind === 'artist') ask.artist = item.id;
	else ask.album = item.id;
	return ask;
}

/** What a card's menu does with all of its songs: play them, queue them, put them in a playlist. */
export async function playOwn(ask: OwnAsk, shuffle: boolean, name: string) {
	openPlayer();
	try {
		const { token } = await api.ownFind({ ...ask, view: 'songs' });
		await api.ownPlay(token, null, shuffle, name);
	} catch (e) {
		toast.error(String(e));
	}
}
export async function queueOwn(ask: OwnAsk, next: boolean, name: string) {
	try {
		await enqueue(await api.ownSongs(ask), next, name);
	} catch {
		toast.error(t('toasts.could_not_queue'));
	}
}
export async function addOwn(ask: OwnAsk) {
	try {
		openAddManyToPlaylist(await api.ownSongs(ask));
	} catch {
		toast.error(t('toasts.could_not_add'));
	}
}

/** The most songs picked with one click, as many as the queue takes at once. */
const PICKED_AT_ONCE = 1000;

/** Songs picked out of a list that never comes whole. Known by their file, so they stay picked while
 *  the list is put in another order. */
export class OwnSelection implements SelectionBar {
	#on = $state(false);
	#rows = $state.raw<ReadonlyMap<string, { at: number; row: OwnSong }>>(new Map());
	#all = $state(false);
	#anchor: number | null = null;
	#turn = 0;
	constructor(readonly list: OwnList) {}

	get active() {
		return this.#on;
	}
	enter() {
		this.#on = true;
	}
	exit() {
		this.#on = false;
		this.clear();
	}
	clear() {
		this.#rows = new Map();
		this.#anchor = null;
		this.#turn++;
	}
	get count() {
		return this.#rows.size;
	}
	#picked = $derived([...this.#rows.values()].sort((a, b) => a.at - b.at).map((p) => p.row));
	#songs = $derived(this.#picked.map((r) => r.song));
	get songs() {
		return this.#songs;
	}
	get files() {
		return this.#picked.map((r) => r.file).filter(Boolean);
	}
	readonly hidden = 0;
	readonly pending = 0;
	readonly lost = 0;
	/** A download has no file of its own to go by. */
	#key = (row: OwnSong) => row.file || row.song.video_id;
	has(row: OwnSong) {
		return this.#rows.has(this.#key(row));
	}
	/** Row `at`, or with `range` from the last one picked to it, of those that are loaded. */
	toggle(at: number, range = false) {
		const rows = new Map(this.#rows);
		const from = range ? (this.#anchor ?? at) : at;
		for (let i = Math.min(from, at); i <= Math.max(from, at); i++) {
			const line = this.list.at(i);
			if (typeof line !== 'object' || !('song' in line)) continue;
			const key = this.#key(line.song);
			if (range || !rows.delete(key)) rows.set(key, { at: i, row: line.song });
		}
		this.#anchor = at;
		this.#rows = rows;
	}
	get selectAllCount() {
		return Math.min(this.list.total, PICKED_AT_ONCE);
	}
	get allSelected() {
		return this.count > 0 && this.count >= this.selectAllCount;
	}
	get selectingAll() {
		return this.#all;
	}
	async selectAll() {
		if (this.#all) return;
		const turn = this.#turn;
		this.#all = true;
		try {
			const lines = await this.list.first(PICKED_AT_ONCE);
			if (turn !== this.#turn) return;
			const rows = new Map(this.#rows);
			lines.forEach((l, at) => {
				if (typeof l === 'object' && 'song' in l) rows.set(this.#key(l.song), { at, row: l.song });
			});
			this.#rows = rows;
		} catch (e) {
			toast.error(String(e));
		} finally {
			this.#all = false;
		}
	}
}

export async function saveCopy(file: string) {
	try {
		if (await api.ownSaveCopy(file)) toast.success(t('own.copy_saved'));
	} catch (e) {
		toast.error(e === 'disk' ? t('own.disk_full') : cloudError(e));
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
	const listening = [
		api.onOwnChanged((s) => s === source && music.refresh()),
		api.onOwnMarks(() => music.remark())
	];
	if (source === 'cloud') {
		api.ownKept()
			.then((k) => (kept.status = k))
			.catch(() => {});
		listening.push(api.onOwnKept((k) => (kept.status = k)));
	}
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
