<script lang="ts">
	// The user's own music, however much there is, as the Local and Cloud tabs both show it: a table of
	// songs or a grid of covers, a search over all of it, filters, orders, and the way into a genre, a
	// year or a folder.
	import { HugeiconsIcon, type IconSvgElement } from '@hugeicons/svelte';
	import {
		ArrowDown01Icon,
		ArrowLeft01Icon,
		ArrowRight01Icon,
		ArrowUp01Icon,
		Calendar03Icon,
		FilterHorizontalIcon,
		Folder01Icon,
		MusicNote01Icon,
		MusicNoteSquare02Icon,
		PlayIcon,
		Playlist02Icon,
		ShuffleIcon,
		SortingAZ01Icon,
		Tag01Icon,
		UserSharingIcon
	} from '@hugeicons/core-free-icons';
	import { onMount } from 'svelte';
	import * as api from '$lib/api';
	import type { OwnSort, OwnView } from '$lib/api';
	import { Button } from '$lib/components/ui/button';
	import * as Popover from '$lib/components/ui/popover';
	import { t } from '$lib/i18n.svelte';
	import { pinned } from '$lib/topglass.svelte';
	import {
		bytes,
		cardAsk,
		keepOffline,
		lasting,
		many,
		ORDERS,
		ownMusic,
		OwnSelection,
		SHELVES,
		songsLine
	} from '$lib/own.svelte';
	import { playback, toast } from '$lib/player.svelte';
	import AuraLoader from './AuraLoader.svelte';
	import ErrorState from './ErrorState.svelte';
	import MediaCard from './MediaCard.svelte';
	import OwnKeep from './OwnKeep.svelte';
	import OwnShelf from './OwnShelf.svelte';
	import OwnSongRow, { tableAt } from './OwnSongRow.svelte';
	import OwnTile from './OwnTile.svelte';
	import OwnWindow from './OwnWindow.svelte';
	import PlaylistMenu from './PlaylistMenu.svelte';
	import TrackFilter from './TrackFilter.svelte';
	import TrackSelectButton from './TrackSelectButton.svelte';
	import TrackSelectionBar from './TrackSelectionBar.svelte';

	let {
		source,
		name,
		placeholder,
		nothing,
		tabs
	}: {
		source: api.OwnSource;
		/** What the queue says it plays from. */
		name: string;
		placeholder: string;
		nothing: (query: string) => string;
		/** Views to switch between here, for a page that has no other way to them. */
		tabs?: OwnView[];
	} = $props();

	const music = $derived(ownMusic[source]);
	$effect(() => music.follow());

	const VIEWS: Record<OwnView, { title: () => string; icon: IconSvgElement }> = {
		songs: { title: () => t('common.songs'), icon: MusicNote01Icon },
		albums: { title: () => t('common.albums'), icon: MusicNoteSquare02Icon },
		artists: { title: () => t('common.artists'), icon: UserSharingIcon },
		genres: { title: () => t('own.genres'), icon: Tag01Icon },
		years: { title: () => t('own.years'), icon: Calendar03Icon },
		folders: { title: () => t('local.folders'), icon: Folder01Icon },
		playlists: { title: () => t('common.playlists'), icon: Playlist02Icon }
	};
	const CLOUDS: Record<string, string> = { 'aura-onedrive': 'OneDrive', 'aura-dropbox': 'Dropbox' };
	const FOUND: OwnView[] = ['songs', 'albums', 'artists'];
	const inFolder = $derived(music.place?.folder);
	const chips = $derived.by(() => {
		if (inFolder) return [];
		const own = tabs && !music.place ? tabs : music.narrowed || music.view !== 'songs' ? FOUND : [];
		return own.length && !own.includes(music.view) ? [...own, music.view] : own;
	});
	function count(v: OwnView): number | undefined {
		if (music.counts?.[v] !== undefined) return music.counts[v];
		if (v === music.view && v !== 'songs' && music.cards.ready) return music.cards.total;
		return music.narrowed || v === 'years' ? undefined : music.overview?.[v];
	}

	// --- orders and filters ------------------------------------------------------------------------
	const orders = $derived(ORDERS[music.view] ?? (inFolder ? ORDERS.songs! : []));
	function orderName(by: OwnSort): string {
		if (by === 'name') {
			if (music.view === 'artists') return t('sort.artist');
			if (music.view === 'genres') return t('columns.genre');
			if (music.view === 'years') return t('columns.year');
			return t('columns.title');
		}
		return {
			artist: t('sort.artist'),
			album: t('columns.album'),
			year: t('columns.year'),
			quality: t('own.quality'),
			duration: t('columns.duration'),
			size: t('own.size'),
			added: t('columns.added'),
			songs: t('common.songs'),
			plays: t('own.plays'),
			heard: t('own.heard')
		}[by];
	}
	const KINDS: { kind: api.OwnKind; title: () => string }[] = [
		{ kind: 'album', title: () => t('common.albums') },
		{ kind: 'ep', title: () => t('local.eps') },
		{ kind: 'single', title: () => t('local.singles') }
	];
	const canFilter = $derived(music.filters > 0 || FOUND.includes(music.view) || !!inFolder);
	let genres = $state.raw<{ id: string; name: string }[]>([]);
	let years = $state.raw<number[]>([]);
	/** The choices, asked for as the filter opens. */
	async function choices(open: boolean) {
		if (!open) return;
		const all = async (view: 'genres' | 'years', sort: OwnSort) => {
			const { token } = await api.ownFind({ source, view, sort, desc: true });
			const rows = await api.ownRows(token, 0, 300);
			return rows.flatMap((r) => (typeof r === 'object' && 'card' in r ? [r.card] : []));
		};
		try {
			const [g, y] = await Promise.all([all('genres', 'songs'), all('years', 'name')]);
			genres = g.map((c) => ({ id: c.item.id, name: c.item.title }));
			years = y.map((c) => c.year || Number(c.item.title)).filter(Boolean);
		} catch (e) {
			toast.error(String(e));
		}
	}

	const MARKS: { mark: api.OwnMark; title: () => string }[] = [
		{ mark: 'liked', title: () => t('own.liked') },
		{ mark: 'kept', title: () => t('own.kept') }
	];
	const marks = $derived(MARKS.filter((m) => source === 'cloud' || m.mark !== 'kept'));
	const shelves = $derived(SHELVES.filter((s) => source === 'cloud' || !s.cloudOnly));

	// --- picking songs -----------------------------------------------------------------------------
	const selection = $derived(new OwnSelection(music.songs));
	const canSelect = $derived(music.withSongs && music.songs.total > 0);
	/** What was picked is of the list it was picked in. */
	const listOf = $derived(JSON.stringify([music.view, music.place]));
	$effect(() => {
		void listOf;
		return () => selection.exit();
	});
	function downloadPicked() {
		keepOffline({ files: selection.files });
		selection.exit();
	}

	// --- the lists ---------------------------------------------------------------------------------
	const ROW = 56;
	let width = $state(0);
	let shelfPx = $state(0);
	const table = $derived(tableAt(width, music.songs.total));
	const covers = $derived(['albums', 'artists', 'playlists'].includes(music.view));
	const GAP = 8;
	/** A card has a margin of its own: the covers line up with the page's edges, not the cards. */
	const room = $derived(covers ? width + 2 * GAP : width);
	const per = $derived.by(() => {
		const most = Math.max(1, Math.floor((room + GAP) / ((covers ? 168 : 216) + GAP)));
		if (covers) return most;
		// A few tiles come out in even rows, a column or two less if that is what it takes.
		const { total } = music.cards;
		const tries = [most, most - 1, most - 2].filter((n) => n > 1);
		return tries.find((n) => total % n === 0) ?? most;
	});
	const cell = $derived((room - GAP * (per - 1)) / per);
	/** A cover as wide as its column, and room for a name of two lines and who it is by, or whether
	 *  the user is subscribed. */
	const cardPx = $derived(covers ? Math.round(cell) + (music.view === 'artists' ? 90 : 72) : 124);
	const COLORS = [
		'#8B5CF6, #4C1D95',
		'#FF5C8A, #B3205C',
		'#FFB547, #B5620B',
		'#2FA6F0, #114A86',
		'#1FC9B0, #0B6E6E',
		'#6A5BFF, #2A1F8F',
		'#FF7A59, #A8321A',
		'#4CC36A, #17663A'
	];
	const colorOf = (id: string) => {
		let h = 0;
		for (const c of id) h = (h * 31 + c.charCodeAt(0)) >>> 0;
		return COLORS[h % COLORS.length];
	};

	function enter({ item, year }: api.OwnCard) {
		const { id, title } = item;
		if (music.view === 'genres') music.enter({ name: title, genre: id });
		else if (music.view === 'years') music.enter({ name: title, year: year || Number(title) });
		else music.enter({ name: title, folder: id });
		toStart();
	}
	/** Another list starts at its top, not where the last one was. */
	let head = $state<HTMLElement>();
	let barPx = $state(0);
	/** The titlebar, which the page runs under. */
	const CHROME = 36;
	function toStart() {
		const main = head?.closest('[data-app-main]');
		if (!head || !main) return;
		const over = main.getBoundingClientRect().top + CHROME - head.getBoundingClientRect().top;
		if (over > 0) main.scrollTop -= over;
	}
	/** Searching wants the page for what it finds, not for the photo. */
	function toHead() {
		const main = head?.closest('[data-app-main]');
		if (!head || !main) return;
		const below = head.getBoundingClientRect().top - main.getBoundingClientRect().top - CHROME;
		if (below > 0) main.scrollTop += below;
	}
	const listed = $derived(JSON.stringify([music.view, music.place, music.query, music.sort]));
	let was = '';
	$effect(() => {
		if (was && was !== listed) toStart();
		was = listed;
	});
	/** Below the shelves, another order is only seen from where the list starts. */
	let listTop = $state<HTMLElement>();
	function sortBy(by: OwnSort) {
		music.sortBy(by);
		const main = head?.closest('[data-app-main]');
		if (!music.atHome || !listTop || !main) return;
		const off = listTop.getBoundingClientRect().top - main.getBoundingClientRect().top;
		const top = main.scrollTop + off - CHROME - barPx;
		requestAnimationFrame(() => (main.scrollTop = top));
	}

	/** From the added folder down to the one that is open. */
	const crumbs = $derived.by(() => {
		if (!inFolder) return [];
		const root = music.overview?.roots.find((r) => inFolder === r.path || inFolder.startsWith(r.path));
		const top = root?.path ?? '';
		const cut = top.includes('\\') || inFolder.includes('\\') ? '\\' : '/';
		const last = top.split(/[\\/]/).filter(Boolean).pop() ?? top;
		const out = top ? [{ name: CLOUDS[top] ?? last, folder: top }] : [];
		let at = top;
		for (const part of inFolder.slice(top.length).split(/[\\/]/).filter(Boolean)) {
			at = at && !/[\\/]$/.test(at) ? `${at}${cut}${part}` : `${at}${part}`;
			out.push({ name: part, folder: at });
		}
		return out;
	});
	function back() {
		const up = crumbs[crumbs.length - 2];
		if (up) return music.enter(up);
		const { place } = music;
		music.show(place?.folder ? 'folders' : place?.genre ? 'genres' : place?.year ? 'years' : music.home);
	}

	// --- letters -----------------------------------------------------------------------------------
	const list = $derived(music.view === 'songs' || (inFolder && !music.cards.total) ? music.songs : music.cards);
	const letters = $derived.by(() => {
		if (list.total < 150 || list.letters.length < 4 || inFolder) return [];
		// Titles in several alphabets have more first letters than the rail has room for.
		const every = Math.ceil(list.letters.length / 30);
		return list.letters.filter((_, i) => i % every === 0);
	});
	let first = $state(0);
	const letter = $derived(letters.findLast(([, i]) => i <= first)?.[0]);
	let shown = $state<{ show: (i: number) => void }>();

	const from = $derived(music.place?.name ?? name);
	const facts = $derived(
		[songsLine(music.songs.total), lasting(music.songs.secs), bytes(music.songs.size)].join(' · ')
	);
	const empty = $derived(
		(!music.withSongs || (music.songs.ready && !music.songs.total)) &&
			(music.view === 'songs' || (music.cards.ready && !music.cards.total))
	);
	const failed = $derived(music.withSongs ? music.songs.failed : music.cards.failed);
	function pressRow(i: number, id: string, e: MouseEvent | KeyboardEvent) {
		if (selection.active) return selection.toggle(i, e.shiftKey);
		// The second of a double click: the first one played it, and this one would pause it.
		if (e.detail > 1) return;
		if (playback.now?.videoId === id) api.togglePause().catch((e) => toast.error(String(e)));
		else music.songs.play(i, false, from);
	}
	onMount(() => () => (first = 0));
</script>

{#snippet pick(on: boolean, label: string, onclick: () => void)}
	<button
		class="cursor-pointer rounded-full border px-3 py-1 text-xs {on
			? 'border-primary bg-primary text-primary-foreground'
			: ''}"
		aria-pressed={on}
		{onclick}>{label}</button
	>
{/snippet}

{#snippet tableHead()}
	{@const sorted = music.view === 'songs' ? music.sort.by : null}
	{#snippet head(by: OwnSort, label: string, cls = '')}
		<button
			class="flex cursor-pointer items-center gap-1 hover:text-foreground {cls} {sorted === by
				? 'text-primary'
				: ''}"
			onclick={() => music.view === 'songs' && sortBy(by)}
		>
			{label}
			{#if sorted === by}
				<HugeiconsIcon
					icon={ArrowUp01Icon}
					altIcon={ArrowDown01Icon}
					showAlt={music.sort.desc}
					class="h-3 w-3"
				/>
			{/if}
		</button>
	{/snippet}
	<div
		class="grid items-center gap-3 border-b px-2 pb-2 text-xs font-semibold text-muted-foreground"
		style="grid-template-columns:{table.grid}"
	>
		<span class="text-center">#</span>
		<span></span>
		{@render head('name', t('columns.title'))}
		{#if table.artist}{@render head('artist', t('sort.artist'))}{/if}
		{#if table.album}{@render head('album', t('columns.album'))}{/if}
		{#if table.year}{@render head('year', t('columns.year'))}{/if}
		{#if table.genre}<span>{t('columns.genre')}</span>{/if}
		{#if table.quality}{@render head('quality', t('own.quality'))}{/if}
		{@render head('duration', t('columns.duration'), 'justify-self-end')}
		<span></span>
		<span></span>
	</div>
{/snippet}

<!-- A page long at least: another list taking its place does not pull the page up. -->
<section class="min-h-screen">
	<div bind:this={head}></div>
	<!-- What finds a song in a long list stays at hand all the way down it. -->
	<div
		{@attach pinned}
		bind:offsetHeight={barPx}
		class="top-glass top-glass-slim sticky top-0 z-10 pt-2"
	>
		<div class="mb-3 flex flex-wrap items-center gap-2">
			{#if music.place}
				<Button variant="outline" size="icon-sm" class="rounded-full" aria-label={t('common.back')} onclick={back}>
					<HugeiconsIcon icon={ArrowLeft01Icon} class="h-4 w-4" />
				</Button>
				{#if crumbs.length}
					<nav class="flex min-w-0 flex-wrap items-center gap-1 text-lg font-bold">
						{#each crumbs as c, i (c.folder)}
							{#if i}<HugeiconsIcon icon={ArrowRight01Icon} class="h-4 w-4 text-muted-foreground" />{/if}
							<button
								class="cursor-pointer text-left [overflow-wrap:anywhere] hover:text-foreground {i === crumbs.length - 1
									? ''
									: 'text-muted-foreground'}"
								onclick={() => music.enter(c)}>{c.name}</button
							>
						{/each}
					</nav>
				{:else}
					<h3 class="min-w-0 text-2xl font-bold [overflow-wrap:anywhere]">{music.place.name}</h3>
				{/if}
			{/if}
			{#if chips.length}
				{#each chips as v (v)}
					{@const n = count(v)}
					<Button
						size="sm"
						variant={music.view === v ? 'default' : 'outline'}
						class="gap-2 rounded-full"
						aria-pressed={music.view === v}
						onclick={() => (music.view = v)}
					>
						<HugeiconsIcon icon={VIEWS[v].icon} class="h-4 w-4" />
						{VIEWS[v].title()}
						{#if n !== undefined}<span class="tabular-nums opacity-70">{many(n)}</span>{/if}
					</Button>
				{/each}
			{:else if !music.place}
				<h3 class="text-2xl font-bold">{VIEWS[music.view].title()}</h3>
			{/if}
			<div class="ml-auto flex flex-wrap items-center gap-2">
				{#if canSelect}
					<TrackSelectButton {selection} />
				{/if}
				<TrackFilter bind:value={music.query} {placeholder} onfocus={toHead} wide />
				{#if canFilter}
					<Popover.Root onOpenChange={choices}>
						<Popover.Trigger>
							{#snippet child({ props })}
								<Button
									{...props}
									size="sm"
									variant={music.filters ? 'secondary' : 'outline'}
									class="gap-2 rounded-full"
								>
									<HugeiconsIcon icon={FilterHorizontalIcon} class="h-4 w-4" />
									{t('own.filter')}
									{#if music.filters}<span class="text-primary">{music.filters}</span>{/if}
								</Button>
							{/snippet}
						</Popover.Trigger>
						<Popover.Content side="bottom" align="end" class="max-h-[min(60vh,var(--bits-popover-content-available-height))] w-96 overflow-y-auto">
							<div class="flex flex-wrap items-center gap-1.5">
								{@render pick(music.hires, 'Hi-Res', () => (music.hires = !music.hires))}
								{@render pick(music.lossless, t('own.lossless'), () => (music.lossless = !music.lossless))}
								{#each marks as m (m.mark)}
									{@render pick(music.mark === m.mark, m.title(), () =>
										(music.mark = music.mark === m.mark ? undefined : m.mark))}
								{/each}
								{#if music.view === 'albums'}
									{#each KINDS as k (k.kind)}
										{@render pick(music.kind === k.kind, k.title(), () =>
											(music.kind = music.kind === k.kind ? undefined : k.kind))}
									{/each}
								{/if}
								{#if music.filters}
									<button
										class="ml-auto cursor-pointer px-2 text-xs text-muted-foreground hover:text-foreground"
										onclick={() => music.clearFilters()}>{t('common.reset')}</button
									>
								{/if}
							</div>
							{#if genres.length && !music.place?.genre}
								<div>
									<div class="mb-2 text-xs font-semibold">{t('own.genres')}</div>
									<div class="flex flex-wrap gap-1.5">
										{#each genres as g (g.id)}
											{@render pick(music.genre?.id === g.id, g.name, () =>
												(music.genre = music.genre?.id === g.id ? undefined : g))}
										{/each}
									</div>
								</div>
							{/if}
							{#if years.length && !music.place?.year}
								<div>
									<div class="mb-2 text-xs font-semibold">{t('own.years')}</div>
									<div class="flex flex-wrap gap-1.5">
										{#each years as y (y)}
											{@render pick(music.year === y, String(y), () =>
												(music.year = music.year === y ? undefined : y))}
										{/each}
									</div>
								</div>
							{/if}
						</Popover.Content>
					</Popover.Root>
				{/if}
				{#if orders.length}
					<Popover.Root>
						<Popover.Trigger>
							{#snippet child({ props })}
								<Button {...props} size="sm" variant="outline" class="gap-2 rounded-full" aria-label={t('sort.label')}>
									<HugeiconsIcon icon={SortingAZ01Icon} class="h-4 w-4" />
									{orderName(music.sort.by)}
								</Button>
							{/snippet}
						</Popover.Trigger>
						<Popover.Content side="bottom" align="end" data-glass="menu" class="w-52 gap-0 p-2">
							{#each orders as by (by)}
								{@const on = music.sort.by === by}
								<button
									class="flex cursor-pointer items-center justify-between rounded-xl px-3 py-2 text-left hover:bg-accent/20 {on
										? 'text-primary'
										: ''}"
									onclick={() => sortBy(by)}
								>
									{orderName(by)}
									{#if on}
										<HugeiconsIcon
											icon={ArrowUp01Icon}
											altIcon={ArrowDown01Icon}
											showAlt={music.sort.desc}
											class="h-4 w-4"
										/>
									{/if}
								</button>
							{/each}
						</Popover.Content>
					</Popover.Root>
				{/if}
			</div>
		</div>

		{#if music.narrowed && music.withSongs && music.songs.total}
			<div class="mb-4 flex flex-wrap items-center gap-2">
				<Button size="sm" class="gap-2 rounded-full" onclick={() => music.playAll(false, from)}>
					<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" /> {t('common.play_all')}
				</Button>
				<Button size="sm" variant="outline" class="gap-2 rounded-full" onclick={() => music.playAll(true, from)}>
					<HugeiconsIcon icon={ShuffleIcon} class="h-4 w-4" /> {t('common.shuffle')}
				</Button>
				{#if source === 'cloud'}<OwnKeep ask={music.asked} />{/if}
				<span class="ml-1 text-sm text-muted-foreground">{facts}</span>
			</div>
		{/if}

		{#if width && music.view === 'songs' && music.songs.total && !music.atHome}
			<div class={letters.length ? 'pr-7' : ''}>{@render tableHead()}</div>
		{/if}
	</div>

	{#if failed}
		<ErrorState message={failed} onRetry={() => music.refresh()} />
	{:else if empty}
		<p class="py-6 text-sm text-muted-foreground">
			{music.query.trim() ? nothing(music.query.trim()) : t('local.nothing_of_kind')}
		</p>
	{/if}

	{#if music.atHome}
		<div class="pt-2" bind:clientWidth={shelfPx}>
			{#each shelves as shelf (shelf.id)}
				<OwnShelf {source} {shelf} width={shelfPx} />
			{/each}
		</div>
	{/if}

	<div bind:this={listTop}></div>
	{#if music.atHome}
		<h3 class="mb-3 text-2xl font-bold">
			{music.view === 'songs' ? t('own.all_songs') : VIEWS[music.view].title()}
		</h3>
		{#if width && music.view === 'songs' && music.songs.total}
			<div class={letters.length ? 'pr-7' : ''}>{@render tableHead()}</div>
		{/if}
	{/if}
	<div class="flex gap-1">
		<div class="min-w-0 flex-1" bind:clientWidth={width}>
			{#if width && music.view !== 'songs' && music.cards.total}
				<div class="{inFolder ? 'mb-4' : ''} {covers ? '-mx-2' : ''}">
					<OwnWindow
						bind:this={shown}
						bind:at={first}
						under={barPx + CHROME}
						total={music.cards.total}
						rowPx={cardPx}
						{per}
						overscan={2}
						want={(a, b) => music.cards.want(a, b)}
					>
						{#snippet row(r)}
							<div
								class="grid overflow-hidden"
								style="height:{cardPx}px;gap:{GAP}px;grid-template-columns:repeat({covers
									? per
									: Math.min(per, music.cards.total - r * per)},minmax(0,1fr))"
							>
								{#each { length: Math.min(per, music.cards.total - r * per) } as _, c (c)}
									{@const line = music.cards.at(r * per + c)}
									{#if typeof line === 'object' && 'card' in line}
										{@const card = line.card}
										{#if covers}
											<MediaCard
												item={card.item}
												own={music.view === 'playlists' ? undefined : cardAsk(source, card)}
											/>
										{:else}
											<OwnTile
												title={CLOUDS[card.item.title] ?? card.item.title}
												line={songsLine(card.songs)}
												faces={card.faces}
												colors={colorOf(card.item.id)}
												onclick={() => enter(card)}
											>
												{#snippet menu()}
													<PlaylistMenu
														item={{
															...card.item,
															title: CLOUDS[card.item.title] ?? card.item.title,
															kind: 'playlist'
														}}
														own={cardAsk(source, card, music.view)}
														showPin={false}
														triggerClass="on-hover absolute right-2 top-2 flex h-7 w-7 cursor-pointer items-center justify-center rounded-full bg-black/45 text-white group-hover/tile:visible"
													/>
												{/snippet}
											</OwnTile>
										{/if}
									{:else}
										<div class={covers ? 'p-2' : ''}>
											<div class="{covers ? 'aspect-square' : 'h-[7.25rem]'} w-full rounded-xl bg-muted"></div>
										</div>
									{/if}
								{/each}
							</div>
						{/snippet}
					</OwnWindow>
				</div>
			{/if}
			{#if width && music.withSongs && music.songs.total}
				{#if inFolder}{@render tableHead()}{/if}
				{#if music.view === 'songs'}
					<OwnWindow
						bind:this={shown}
						bind:at={first}
						under={barPx + CHROME}
						total={music.songs.total}
						rowPx={ROW}
						want={(a, b) => music.songs.want(a, b)}
						row={songRow}
					/>
				{:else}
					<OwnWindow
						under={barPx + CHROME}
						total={music.songs.total}
						rowPx={ROW}
						want={(a, b) => music.songs.want(a, b)}
						row={songRow}
					/>
				{/if}
			{:else if width && !empty && !failed && !(music.withSongs ? music.songs : music.cards).ready}
				<div class="flex justify-center py-10"><AuraLoader class="h-8 w-8" /></div>
			{/if}
		</div>
		{#if letters.length}
			<!-- Beside the list as it scrolls: straight to a letter of a long one. -->
			<nav
				class="sticky flex h-[calc(100vh-18rem)] max-h-[36rem] w-6 shrink-0 flex-col items-center justify-between self-start text-[0.6875rem] font-semibold text-muted-foreground"
				style="top:{barPx + 8}px"
				aria-label={t('sort.label')}
			>
				{#each letters as [char, i] (i)}
					<button
						class="w-full cursor-pointer leading-none hover:text-foreground {char === letter ? 'text-primary' : ''}"
						onclick={() => shown?.show(i)}>{char}</button
					>
				{/each}
			</nav>
		{/if}
	</div>
</section>
<TrackSelectionBar {selection} {from} onDownload={source === 'cloud' ? downloadPicked : undefined} />

{#snippet songRow(i: number)}
	{@const line = music.songs.at(i)}
	{#if typeof line === 'object' && 'song' in line}
		<OwnSongRow
			row={line.song}
			index={i}
			{table}
			picked={selection.active ? selection.has(line.song) : undefined}
			onplay={(e) => pressRow(i, line.song.song.video_id, e)}
		/>
	{:else}
		<!-- On its way, or deleted since the list was made. -->
		<div class="flex h-14 items-center gap-3 px-2" aria-hidden="true">
			<span class="w-10 text-center text-xs tabular-nums text-muted-foreground">{many(i + 1)}</span>
			<span class="h-10 w-10 rounded-md bg-muted"></span>
			<span class="h-3 w-48 rounded bg-muted"></span>
		</div>
	{/if}
{/snippet}
