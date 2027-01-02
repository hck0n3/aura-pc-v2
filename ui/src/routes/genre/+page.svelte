<script lang="ts">
	// A genre or a mood: its colour and its covers in the header, then who and what plays in it. The
	// songs, the artists and the records are those of the category's first playlist, which is what
	// YouTube Music puts forward for it; the category itself only holds playlists.
	import { page } from '$app/state';
	import { goto } from '$app/navigation';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { PlayIcon, ShuffleIcon } from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import type { ArtistPage, BrowseItem, HomeSection, PlaylistPage } from '$lib/api';
	import AuraLoader from '$lib/components/AuraLoader.svelte';
	import ErrorState from '$lib/components/ErrorState.svelte';
	import MediaCard from '$lib/components/MediaCard.svelte';
	import SectionHeading from '$lib/components/SectionHeading.svelte';
	import Shelf from '$lib/components/Shelf.svelte';
	import Shelves from '$lib/components/Shelves.svelte';
	import TrackRow from '$lib/components/TrackRow.svelte';
	import { hrefFor } from '$lib/browse';
	import { coverMissed } from '$lib/cover';
	import { albumsOf, toneOf } from '$lib/genre';
	import { seen } from '$lib/hidden.svelte';
	import { t } from '$lib/i18n.svelte';
	import { getCached, putCached } from '$lib/pagecache';
	import { keptUntil } from '$lib/pagekeep';
	import { openAddToPlaylist, playback, playFrom } from '$lib/player.svelte';
	import { firstCover, isCollage, maybeCollage } from '$lib/playlistcover';
	import { topArtists } from '$lib/playlistfacts';
	import { reveal } from '$lib/reveal.svelte';
	import { thumb } from '$lib/thumb';

	const ARTISTS = 8;
	const SONGS = 12;
	const RECORDS = 20;
	const FAN = 5;

	const params = $derived(page.url.searchParams.get('params') ?? '');
	const title = $derived(page.url.searchParams.get('title') ?? '');
	const genre = $derived(page.url.searchParams.get('kind') === 'genres');
	const tone = $derived(
		toneOf(page.url.searchParams.get('color')) ?? 'color-mix(in srgb, var(--primary) 45%, #000)'
	);

	let read = $state.raw<HomeSection[]>([]);
	const sections = $derived(
		read.map((s) => ({ ...s, items: seen(s.items) })).filter((s) => s.items.length)
	);
	let lead = $state.raw<PlaylistPage | null>(null);
	const tracks = $derived(seen(lead?.items ?? []));
	let faces = $state.raw<BrowseItem[]>([]);
	const artists = $derived(seen(faces));
	let loading = $state(true);
	let error = $state<string | null>(null);
	const rv = reveal();

	const all = $derived(sections.flatMap((s) => s.items));
	const first = (list: HomeSection[]) =>
		list.flatMap((s) => s.items).find((i) => i.kind === 'playlist');
	const featured = $derived(first(sections));
	const fan = $derived(all.filter((i) => i.thumbnail).slice(0, FAN));
	const songs = $derived(tracks.slice(0, SONGS));
	const records = $derived(seen(albumsOf(tracks)).slice(0, RECORDS));
	const names = $derived(
		topArtists(tracks)
			.slice(0, 4)
			.map((a) => a.name)
			.join(', ')
	);

	/** Asked for once: the pages these come from share their cache with the playlist's and the artist's. */
	async function cached<T>(key: string, ask: () => Promise<T>): Promise<T> {
		const hit = getCached<T>(key);
		if (hit) return hit;
		const fresh = await ask();
		putCached(key, fresh);
		return fresh;
	}

	async function load(p: string) {
		const key = `list:genre:${p}`;
		const here = () => p === params && !left;
		const hit = getCached<HomeSection[]>(key);
		read = hit ?? [];
		loading = !hit;
		error = null;
		rv.reset();
		try {
			const asked = api.getMoodShelves(p);
			const kept = hit ? null : await keptUntil(key, asked);
			if (kept && here()) {
				read = kept.data;
				loading = false;
			}
			const fresh = await asked;
			if (!here()) return;
			read = fresh;
			putCached(key, fresh);
		} catch (e) {
			if (here() && !sections.length) error = String(e);
		} finally {
			if (here()) loading = false;
		}
	}

	let left = false;
	$effect(() => () => {
		left = true;
	});
	$effect(() => void load(params));

	const leadId = $derived(featured?.id);
	$effect(() => {
		const id = leadId;
		lead = null;
		faces = [];
		if (!id) return;
		let gone = false;
		void (async () => {
			// The page is whole without any of this.
			const list = await cached(`playlist:${id}`, () => api.getPlaylist(id)).catch(() => null);
			if (gone || !list) return;
			lead = list;
			const top = topArtists(seen(list.items)).slice(0, ARTISTS);
			const cards = await Promise.all(
				top.map(async (a): Promise<BrowseItem> => {
					const found = await cached<ArtistPage>(`artist:${a.id}`, () => api.getArtist(a.id)).catch(
						() => null
					);
					return {
						kind: 'artist',
						id: a.id,
						title: found?.name ?? a.name,
						subtitle: found?.monthlyListeners ?? found?.subscribers,
						thumbnail: found?.avatar ?? found?.thumbnail
					};
				})
			);
			if (!gone) faces = cards;
		})();
		return () => (gone = true);
	});

	function play(start: number | null, shuffle?: boolean) {
		if (featured && lead)
			void playFrom(featured, tracks, start, featured.id, shuffle, lead.continuation);
	}

	function showMore(s: HomeSection) {
		const q = new URLSearchParams({ id: s.moreBrowseId!, title: s.title });
		if (s.moreParams) q.set('params', s.moreParams);
		goto(`/list?${q.toString()}`);
	}

	/** YouTube's 2x2 picture shows as its first cover, as everywhere else. */
	const firstQuarter = (url: string | undefined) => (img: HTMLElement) => {
		if (!url || !maybeCollage(url)) return;
		void isCollage(url).then((grid) => grid && img.classList.add('origin-top-left', 'scale-200'));
	};
</script>

<div class="page-hero @container relative overflow-hidden p-6 [--pad:1.5rem]">
	<div
		class="absolute inset-0"
		style="background:linear-gradient(115deg, {tone}, color-mix(in srgb, {tone} 40%, #000) 60%, var(--background))"
	></div>
	<div class="absolute inset-x-0 bottom-0 h-24 bg-gradient-to-t from-background to-transparent"></div>
	<div class="relative flex min-h-72 items-center gap-10">
		<div class="min-w-0 flex-1 text-white">
			<div class="text-xs font-semibold uppercase tracking-widest text-white/85">
				{genre ? t('genre.genre') : t('genre.mood')}
			</div>
			<h1 class="mt-1 text-balance font-heading text-5xl font-black tracking-tight @5xl:text-7xl">{title}</h1>
			{#if names}<p class="mt-3 line-clamp-2 text-white/85">{names}</p>{/if}
			{#if tracks.length}
				<div class="content-in mt-5 flex flex-wrap gap-3">
					<button
						class="flex cursor-pointer items-center gap-2 rounded-full bg-primary px-6 py-2.5 text-sm font-semibold text-primary-foreground transition hover:opacity-90"
						onclick={() => play(null)}
					>
						<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" />
						{t('player.play')}
					</button>
					<button
						class="flex cursor-pointer items-center gap-2 rounded-full border border-white/25 bg-black/20 px-5 py-2.5 text-sm font-semibold transition hover:bg-black/35"
						onclick={() => play(null, true)}
					>
						<HugeiconsIcon icon={ShuffleIcon} class="h-4 w-4" />
						{t('common.shuffle')}
					</button>
				</div>
			{/if}
		</div>
		{#if fan.length > 2}
			{@const middle = (fan.length - 1) / 2}
			<div class="content-in hidden shrink-0 pr-6 @3xl:flex">
				{#each fan as item, n (item.id + n)}
					<a
						href={hrefFor(item)}
						title={item.title}
						class="block h-44 w-44 shrink-0 overflow-hidden rounded-2xl bg-muted shadow-2xl @5xl:h-56 @5xl:w-56 {n
							? '-ml-28 @5xl:-ml-34'
							: ''}"
						style="transform:rotate({(n - middle) * 6}deg) translateY({Math.abs(n - middle) * 10}px);z-index:{FAN -
							Math.round(Math.abs(n - middle))}"
					>
						<img
							{@attach firstQuarter(item.thumbnail)}
							src={thumb(firstCover(item.thumbnail), 400)}
							alt=""
							draggable="false"
							class="h-full w-full object-cover"
							onerror={coverMissed}
						/>
					</a>
				{/each}
			</div>
		{/if}
	</div>
</div>

<div class="flex flex-col gap-9 p-6">
	{#if loading}
		<div class="flex justify-center py-16"><AuraLoader /></div>
	{:else if error}
		<ErrorState message={error} onRetry={() => load(params)} />
	{:else if !all.length}
		<p class="text-sm text-muted-foreground">{t('common.nothing_here')}</p>
	{:else}
		{#if artists.length}
			<Shelf title={genre ? t('genre.artists') : t('genre.artists_mood')} items={artists} size="large" />
		{/if}
		{#if songs.length && featured}
			<section class="content-in @container">
				<SectionHeading
					title={t('genre.songs_of', { name: featured.title })}
					onMore={() => goto(hrefFor(featured))}
				/>
				<!-- Down each column, so the rows read in the list's own order. -->
				<div class="gap-x-6 @2xl:columns-2 @5xl:columns-3">
					{#each songs as song, i (song.video_id + ':' + i)}
						<div class="break-inside-avoid">
							<TrackRow
								{song}
								compact
								index={i}
								active={playback.now?.videoId === song.video_id}
								onplay={() => play(i)}
								onAdd={() => openAddToPlaylist(song)}
							/>
						</div>
					{/each}
				</div>
			</section>
		{/if}
		{#if sections.length === 1}
			<!-- A category that is one long list keeps every card in view. -->
			<section>
				<SectionHeading title={sections[0].title || t('common.playlists')} />
				<div class="card-grid">
					{#each all.slice(0, rv.count(all.length)) as item, i (item.id + ':' + i)}
						<MediaCard {item} />
					{/each}
				</div>
				{#if rv.more(all.length)}<div {@attach rv.sentinel}></div>{/if}
			</section>
		{:else}
			<Shelves
				sections={sections.map((s) => ({ ...s, onMore: s.moreBrowseId ? () => showMore(s) : undefined }))}
			/>
		{/if}
		{#if records.length > 2}<Shelf title={t('common.albums')} items={records} />{/if}
	{/if}
</div>
