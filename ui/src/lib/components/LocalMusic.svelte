<script module lang="ts">
	import type { LocalView } from '$lib/localshelves';
	// Module scope, so coming back lands on the shelf you left.
	let lastView: LocalView | undefined;
</script>

<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// The Library page's Local tab: the music that lives on this machine, sorted into albums, EPs,
	// singles and playlists. What Aura downloaded is always here (Rust `download_shelves.rs`), next to
	// the music of the folders the user adds (`local.rs`). Works signed out and offline.
	import { onMount, untrack } from 'svelte';
	import { HugeiconsIcon, type IconSvgElement } from '@hugeicons/svelte';
	import { open } from '@tauri-apps/plugin-dialog';
	import {
		Add01Icon,
		CdIcon,
		Delete02Icon,
		Folder01Icon,
		MusicNote01Icon,
		MusicNoteSquare02Icon,
		PlayIcon,
		Playlist02Icon,
		RefreshIcon,
		ShuffleIcon,
		UserSharingIcon
	} from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import { Button } from '$lib/components/ui/button';
	import * as Dialog from '$lib/components/ui/dialog';
	import ErrorState from './ErrorState.svelte';
	import MediaCard from './MediaCard.svelte';
	import MediaCardSkeleton from './MediaCardSkeleton.svelte';
	import SectionHeading from './SectionHeading.svelte';
	import Shelf from './Shelf.svelte';
	import TrackColumns, { ListColumns } from './TrackColumns.svelte';
	import TrackFilter from './TrackFilter.svelte';
	import TrackRow from './TrackRow.svelte';
	import { artistPage, songCard } from '$lib/browse';
	import { downloads } from '$lib/downloads.svelte';
	import { seen } from '$lib/hidden.svelte';
	import { indexCards, indexSongs, match } from '$lib/localsearch';
	import { leadArtist, mergeShelves, type Merged, type ShelfKind } from '$lib/localshelves';
	import { t, type TranslationKey } from '$lib/i18n.svelte';
	import {
		addLocalFolder,
		local,
		openAddToPlaylist,
		openPlayer,
		playback,
		removeLocalFolder,
		scanLocal,
		toast
	} from '$lib/player.svelte';
	import { thumb, wideThumb } from '$lib/thumb';

	const EMPTY: api.LocalShelves = {
		albums: [],
		eps: [],
		singles: [],
		playlists: [],
		songs: [],
		bytes: 0,
		covered: [],
		files: {}
	};
	let down = $state.raw(EMPTY);
	let ready = $state(false);

	// Files come and go while the app runs, so the tab rescans when you open it (a no-op scan is a
	// stat per file). The startup scan is what keeps deleted music out of the home grid.
	onMount(() => {
		scanLocal();
	});

	// Sorted again when a download ends or the folders change. A batch ends songs one after another,
	// so only the last call of a burst asks, and an answer overtaken by a newer one is dropped.
	const settled = $derived(downloads.rows.filter((d) => d.status === 'done'));
	let turn = 0;
	$effect(() => {
		void settled;
		void local.songs;
		const mine = ++turn;
		const wait = setTimeout(
			() =>
				api
					.localShelves()
					.then((s) => {
						if (mine === turn) down = s;
					})
					.catch(() => {})
					.finally(() => (ready = true)),
			untrack(() => ready) ? 400 : 0
		);
		return () => clearTimeout(wait);
	});

	const all = $derived.by<Merged>(() => {
		const { albums, eps, singles, playlists, artists, songs } = mergeShelves(down, local);
		return {
			albums: seen(albums),
			eps: seen(eps),
			singles: seen(singles),
			playlists: seen(playlists),
			artists: seen(artists),
			songs: seen(songs)
		};
	});

	// --- the filter, as in `MusicCollection`: each keystroke scans plain strings made once ---------
	let query = $state('');
	const q = $derived(query.trim());
	const ix = $derived({
		albums: indexCards(all.albums),
		eps: indexCards(all.eps),
		singles: indexCards(all.singles),
		playlists: indexCards(all.playlists),
		artists: indexCards(all.artists),
		songs: indexSongs(all.songs)
	});
	const found = $derived<Merged>(
		q
			? {
					albums: match(ix.albums, q),
					eps: match(ix.eps, q),
					singles: match(ix.singles, q),
					playlists: match(ix.playlists, q),
					artists: match(ix.artists, q),
					songs: match(ix.songs, q)
				}
			: all
	);

	// --- what is shown -----------------------------------------------------------------------------
	type Tile = { view: ShelfKind; title: TranslationKey; icon: IconSvgElement; colors: string };
	const TILES: Tile[] = [
		{ view: 'albums', title: 'common.albums', icon: MusicNoteSquare02Icon, colors: '#8B5CF6, #4C1D95' },
		{ view: 'eps', title: 'local.eps', icon: CdIcon, colors: '#FF5C8A, #B3205C' },
		{ view: 'singles', title: 'local.singles', icon: MusicNote01Icon, colors: '#FFB547, #B5620B' },
		{ view: 'playlists', title: 'common.playlists', icon: Playlist02Icon, colors: '#1FC9B0, #0B6E6E' }
	];
	const MORE: { view: LocalView; title: TranslationKey; icon: IconSvgElement }[] = [
		{ view: 'songs', title: 'common.songs', icon: MusicNote01Icon },
		{ view: 'artists', title: 'common.artists', icon: UserSharingIcon }
	];

	let picked = $state(lastView);
	const first = $derived(TILES.find((x) => found[x.view].length)?.view ?? 'albums');
	const view = $derived(picked && (found[picked].length || !q) ? picked : first);
	const heading = $derived([...TILES, ...MORE].find((x) => x.view === view)!);
	function show(v: LocalView) {
		picked = lastView = v;
	}

	const cards = $derived(view === 'songs' ? [] : found[view]);
	// A few cards leave most of the page empty, so the other kinds follow them, each as wide as what
	// it holds: several share a line. The songs close the page.
	const SPARSE = 8;
	const FEW = 4;
	const isKind = $derived(view !== 'songs' && view !== 'artists');
	const sparse = $derived(isKind && cards.length > 0 && cards.length <= SPARSE);
	const together = $derived(sparse && cards.length <= FEW);
	const groups = $derived(
		!sparse
			? []
			: [...TILES.filter((x) => x.view === view), ...TILES.filter((x) => x.view !== view)].filter(
					(x) => found[x.view].length && (together || x.view !== view)
				)
	);

	// Thousands of rows or cards mount a page at a time.
	const PAGE = 100;
	let shown = $state(PAGE);
	$effect(() => {
		q;
		view;
		untrack(() => (shown = PAGE));
	});
	function sentinel(node: HTMLElement) {
		const io = new IntersectionObserver(([e]) => e.isIntersecting && (shown += PAGE), {
			rootMargin: '600px 0px'
		});
		io.observe(node);
		return () => io.disconnect();
	}
	const cols = new ListColumns(() => found.songs);
	const row = (s: api.SongItem): api.BrowseItem => ({
		...songCard(s),
		thumbnail: s.thumbnail,
		duration: s.duration,
		albumId: s.album_id,
		explicit: s.explicit,
		isUpload: s.is_upload
	});
	const nowId = $derived(playback.now?.videoId);
	const SOURCE = 'Local music';

	/** What the page shows: with a filter, only what matches it. */
	function playAll(shuffle: boolean) {
		if (!found.songs.length) return;
		openPlayer();
		api.playPlaylist(found.songs, null, undefined, SOURCE, shuffle);
	}

	// --- the photo on top --------------------------------------------------------------------------
	const lead = $derived(leadArtist(all.songs));
	let photo = $state<{ of: string; url?: string }>();
	$effect(() => {
		const id = lead;
		if (!id || untrack(() => photo?.of) === id) return;
		artistPage(id).then((p) => {
			if (lead === id) photo = { of: id, url: p?.thumbnail };
		});
	});
	const cover = $derived(all.songs.find((s) => s.thumbnail)?.thumbnail);
	// A size the CDN doesn't have steps down to the picture as it came. The cover waits for the photo,
	// so one doesn't flash before the other.
	const sources = $derived([
		...(photo?.of === lead && photo?.url ? [wideThumb(photo.url, 1920), photo.url] : []),
		...(cover && (!lead || photo) ? [thumb(cover, 1200)!, cover] : [])
	]);
	let missed = $state(0);
	/** A cover fills the page enlarged and may be all white: dimmed, the text over it reads. */
	const dim = $derived(missed >= sources.length - (cover ? 2 : 0));
	$effect(() => {
		void sources[0];
		missed = 0;
	});

	const size = (n: number) =>
		n >= 1e9 ? `${(n / 1e9).toFixed(1)} GB` : `${Math.max(1, Math.round(n / 1e6))} MB`;
	const facts = $derived(
		(down.bytes
			? all.songs.length === 1
				? t('local.hero_line_one', { size: size(down.bytes) })
				: t('local.hero_line', { songs: all.songs.length, size: size(down.bytes) })
			: t(all.songs.length === 1 ? 'library.songs_count_one' : 'library.songs_count', {
					count: all.songs.length
				}))
	);

	// --- the folders -------------------------------------------------------------------------------
	let folders = $state(false);
	async function pickFolder() {
		const dir = await open({ directory: true, multiple: false, title: t('local.pick_folder_dialog') });
		if (typeof dir === 'string') await addLocalFolder(dir);
	}
	async function forget(path: string) {
		await removeLocalFolder(path);
		toast.success(t('toasts.folder_removed'));
	}
	const PILL = 'gap-2 rounded-full bg-background/60';
</script>

{#if sources[missed]}
	<!-- Behind the page's own heading and tabs too, up to the window's top edge (`page-wash`). -->
	<div
		class="page-wash pointer-events-none absolute right-0 top-0 -z-10 h-[42rem] overflow-hidden"
		aria-hidden="true"
	>
		{#key sources[missed]}
			<img
				src={sources[missed]}
				alt=""
				class="absolute inset-0 h-full w-full object-cover object-[center_22%] {dim
					? 'opacity-50'
					: ''}"
				draggable="false"
				onerror={() => (missed += 1)}
			/>
		{/key}
		<div
			class="absolute inset-0 bg-gradient-to-b from-background/45 via-background/10 via-35% to-background"
		></div>
		<div
			class="absolute inset-0 bg-gradient-to-r from-background/80 via-background/35 via-40% to-transparent to-65%"
		></div>
	</div>
{/if}

{#snippet folderButton()}
	<Button variant="outline" size="sm" class={PILL} onclick={() => (folders = true)}>
		<HugeiconsIcon icon={Folder01Icon} class="h-4 w-4" /> {t('local.folders')}
	</Button>
{/snippet}

<p class="text-xs font-bold uppercase tracking-[0.16em]">{t('local.hero_kicker')}</p>
<h2 class="mt-2 font-heading text-5xl font-black leading-none tracking-[-0.04em] xl:text-6xl">
	{t('local.hero_title')}
</h2>

{#if local.error && !all.songs.length}
	<div class="mt-6"><ErrorState message={local.error} onRetry={() => scanLocal()} /></div>
{:else if !all.songs.length && (!ready || !local.scanned)}
	<div class="card-grid mt-8">
		{#each Array(6) as _, i (i)}
			<MediaCardSkeleton />
		{/each}
	</div>
{:else if !all.songs.length}
	<p class="mt-4 max-w-xl text-sm text-muted-foreground">
		{local.folders.length ? t('local.nothing_playable') : t('local.nothing_yet')}
	</p>
	<div class="mt-5">{@render folderButton()}</div>
{:else}
	<p class="mt-3 text-base text-foreground/75">{facts}</p>
	<div class="mt-5 flex flex-wrap items-center gap-2">
		<Button
			size="sm"
			class="gap-2 rounded-full"
			disabled={!found.songs.length}
			onclick={() => playAll(false)}
		>
			<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" /> {t('common.play_all')}
		</Button>
		<Button
			size="sm"
			variant="outline"
			class={PILL}
			disabled={!found.songs.length}
			onclick={() => playAll(true)}
		>
			<HugeiconsIcon icon={ShuffleIcon} class="h-4 w-4" /> {t('common.shuffle')}
		</Button>
		{#each MORE as m (m.view)}
			<Button
				size="sm"
				variant={view === m.view ? 'secondary' : 'outline'}
				class={view === m.view ? 'gap-2 rounded-full' : PILL}
				aria-pressed={view === m.view}
				onclick={() => show(m.view)}
			>
				<HugeiconsIcon icon={m.icon} class="h-4 w-4" />
				{t(m.title)}
				<span class="opacity-70">{found[m.view].length}</span>
			</Button>
		{/each}
		{@render folderButton()}
		<div class="ml-auto"><TrackFilter bind:value={query} placeholder={t('common.search_your_music')} /></div>
	</div>

	<div class="mb-7 mt-6 grid grid-cols-2 gap-3 lg:grid-cols-4">
		{#each TILES as tile (tile.view)}
			<button
				class="flex cursor-pointer items-center gap-3 rounded-2xl px-5 py-4 text-left text-white transition-[filter] hover:brightness-110 {view ===
				tile.view
					? 'ring-2 ring-foreground'
					: ''}"
				style="background:linear-gradient(135deg, {tile.colors})"
				aria-pressed={view === tile.view}
				onclick={() => show(tile.view)}
			>
				<HugeiconsIcon icon={tile.icon} class="h-6 w-6 shrink-0" />
				<span class="min-w-0 flex-1">
					<span class="block text-base font-bold [overflow-wrap:anywhere]" {@attach fitName(t(tile.title))}>{t(tile.title)}</span>
					<span class="block truncate text-xs text-white/85">
						{t('local.in_total', { count: found[tile.view].length })}
					</span>
				</span>
			</button>
		{/each}
	</div>

	{#if q && !found.songs.length && !cards.length}
		<p class="text-sm text-muted-foreground">{t('local.nothing_matches_device', { query: q })}</p>
	{:else}
		{#if !together}<SectionHeading title={t(heading.title)} icon={heading.icon} />{/if}
		{#if view === 'songs'}
			<div class="content-in" bind:clientWidth={cols.px}>
				<TrackColumns available={cols.available} columns={cols.shown} />
				{#each found.songs.slice(0, shown) as song, i (song.video_id)}
					<TrackRow
						{song}
						index={i}
						lazy
						columns={cols.shown}
						active={song.video_id === nowId}
						onplay={() => {
							openPlayer();
							api.playPlaylist(found.songs, i, undefined, SOURCE);
						}}
						onAdd={() => openAddToPlaylist(song)}
					/>
				{/each}
			</div>
		{:else if together}
			<!-- drawn with the others below -->
		{:else if cards.length}
			{#key view}
				<div class="card-grid content-in">
					{#each cards.slice(0, shown) as item (item.id)}
						<MediaCard {item} />
					{/each}
				</div>
			{/key}
		{:else}
			<p class="text-sm text-muted-foreground">{t('local.nothing_of_kind')}</p>
		{/if}
		{#if (view === 'songs' ? found.songs : cards).length > shown}<div {@attach sentinel}></div>{/if}
		{#if groups.length}
			<div class="flex flex-wrap gap-x-6 gap-y-8 {together ? '' : 'mt-8'}">
				{#each groups as g (g.view)}
					{@const items = found[g.view]}
					<section class="min-w-0 max-w-full" style="flex:0 1 {Math.min(items.length, SPARSE) * 10.5}rem">
						<SectionHeading
							title={t(g.title)}
							icon={g.icon}
							onMore={items.length > SPARSE ? () => show(g.view) : undefined}
						/>
						<div class="flex flex-wrap gap-2">
							{#each items.slice(0, SPARSE) as item (item.id)}
								<div class="min-w-0" style="width:10rem"><MediaCard {item} /></div>
							{/each}
						</div>
					</section>
				{/each}
			</div>
			<div class="mt-8">
				<Shelf
					title={t('common.songs')}
					items={found.songs.slice(0, 24).map(row)}
					onMore={() => show('songs')}
				/>
			</div>
		{/if}
	{/if}
{/if}

<Dialog.Root bind:open={folders}>
	<Dialog.Content>
		<Dialog.Header>
			<Dialog.Title>{t('local.folders')}</Dialog.Title>
			<Dialog.Description>{t('local.folders_hint')}</Dialog.Description>
		</Dialog.Header>
		{#if local.folders.length}
			<ul class="flex max-h-72 flex-col gap-1 overflow-y-auto">
				{#each local.folders as folder (folder)}
					<li class="flex items-center justify-between gap-3 rounded-lg px-2 py-1.5 hover:bg-accent/10">
						<span class="truncate font-mono text-xs text-muted-foreground" title={folder}>
							{folder}
						</span>
						<button
							class="flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-full text-muted-foreground transition hover:bg-destructive/10 hover:text-destructive"
							aria-label={t('a11y.remove_folder')}
							onclick={() => forget(folder)}
						>
							<HugeiconsIcon icon={Delete02Icon} class="h-4 w-4" />
						</button>
					</li>
				{/each}
			</ul>
		{:else}
			<p class="text-sm text-muted-foreground">{t('local.no_folders')}</p>
		{/if}
		{#if local.error}<p class="text-sm text-destructive">{local.error}</p>{/if}
		<Dialog.Footer>
			<Button
				variant="ghost"
				size="sm"
				class="gap-2"
				disabled={local.loading || !local.folders.length}
				onclick={() => scanLocal()}
			>
				<HugeiconsIcon icon={RefreshIcon} class="h-4 w-4" />
				{local.loading ? t('local.scanning') : t('local.rescan')}
			</Button>
			<Button variant="outline" size="sm" class="gap-2" onclick={pickFolder}>
				<HugeiconsIcon icon={Add01Icon} class="h-4 w-4" /> {t('local.add_folder')}
			</Button>
		</Dialog.Footer>
	</Dialog.Content>
</Dialog.Root>
