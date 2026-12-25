<script lang="ts">
	// Beside a playlist's tracks, as `AlbumPanel` is beside an album's: its own facts, whose songs it
	// holds, and the listener's other playlists. Only what is known gets a line, and a card with
	// nothing to say isn't there.
	import { onMount } from 'svelte';
	import * as api from '$lib/api';
	import type { BrowseItem, SongItem } from '$lib/api';
	import { hrefFor } from '$lib/browse';
	import { downloads } from '$lib/downloads.svelte';
	import { currentLocale, t } from '$lib/i18n.svelte';
	import { getCached, putCached } from '$lib/pagecache';
	import { topArtists } from '$lib/playlistfacts';
	import { artistHref } from '$lib/podcasts';
	import { isLiked, library, loadLibrary } from '$lib/player.svelte';
	import { genreOf } from '$lib/songfacts.svelte';
	import { listened, tagOf } from '$lib/stats';
	import { thumb } from '$lib/thumb';
	import { coverMissed } from '$lib/cover';
	import CoverFallback from './CoverFallback.svelte';
	import PlaylistCover from './PlaylistCover.svelte';

	let {
		id,
		items,
		whole,
		total
	}: {
		id: string;
		items: SongItem[];
		/** Every page is in, so what is counted here is the whole list. */
		whole: boolean;
		/** YouTube's own count, while it isn't. */
		total?: number;
	} = $props();

	const ARTISTS = 5;
	const OTHERS = 6;

	const seconds = (s: SongItem) =>
		/^[\d:]+$/.test(s.duration ?? '')
			? s.duration!.split(':').reduce((sum, part) => sum * 60 + Number(part), 0)
			: 0;
	const length = $derived(whole ? items.reduce((sum, s) => sum + seconds(s), 0) : 0);
	const ranked = $derived(topArtists(items));
	/** The two most of its songs have, of those whose genre is known. */
	const genres = $derived.by(() => {
		const count = new Map<string, number>();
		for (const s of items) {
			const g = genreOf(s);
			if (g) count.set(g, (count.get(g) ?? 0) + 1);
		}
		return [...count]
			.sort((a, b) => b[1] - a[1])
			.slice(0, 2)
			.map(([g]) => g)
			.join(', ');
	});
	const part = (count: number) => t('album_info.of', { count, total: items.length });
	const facts = $derived(
		[
			{ label: t('album_info.tracks'), value: whole ? String(items.length) : total ? String(total) : '' },
			{ label: t('album_info.length'), value: length ? listened(length, tagOf(currentLocale.id)) : '' },
			{ label: t('columns.genre'), value: genres },
			{
				label: t('album_info.favourites'),
				value: whole && id !== api.LIKED_MUSIC_ID ? part(items.filter(isLiked).length) : ''
			},
			{
				label: t('album_info.downloaded'),
				value: whole
					? part(items.filter((s) => downloads.any(s.video_id)?.status === 'done').length)
					: ''
			}
		].filter((f) => f.value)
	);

	const top = $derived(ranked.slice(0, ARTISTS));
	// Their photos come from the artist page's own cache, or from asking for that page once.
	let photos = $state<Record<string, string>>({});
	const wanted = $derived(top.map((a) => a.id).join());
	$effect(() => {
		let gone = false;
		for (const who of wanted ? wanted.split(',') : []) {
			const keep = (page: api.ArtistPage) => {
				const url = page.avatar ?? page.thumbnail;
				if (url && !gone) photos[who] = url;
			};
			const hit = getCached<api.ArtistPage>(`artist:${who}`);
			if (hit) keep(hit);
			else
				api.getArtist(who)
					.then((page) => {
						putCached(`artist:${who}`, page);
						keep(page);
					})
					.catch(() => {}); // the name is enough
		}
		return () => (gone = true);
	});
	let tall = $state(0);
	onMount(() => void loadLibrary());
	const others = $derived(
		library.items.filter((i: BrowseItem) => i.kind === 'playlist' && i.id !== id).slice(0, OTHERS)
	);
</script>

<!-- A playlist is long and this isn't: it stops once its last card is in view, instead of leaving an
     empty column beside the rest of the rows. -->
<aside
	bind:clientHeight={tall}
	class="flex flex-col gap-4 xl:sticky"
	style:top="min(calc(var(--chrome-top, 0px) + 1.25rem), calc(100vh - {tall}px - var(--above-bar, 0px) - 1rem))"
>
	{#if facts.length}
		<section class="rounded-2xl border bg-card/60 p-4">
			<h2 class="font-heading text-sm font-bold">{t('playlist_info.about')}</h2>
			<dl class="mt-3 flex flex-col gap-2.5 text-sm">
				{#each facts as fact (fact.label)}
					<div class="flex items-baseline justify-between gap-4">
						<dt class="shrink-0 text-muted-foreground">{fact.label}</dt>
						<dd class="min-w-0 text-right font-medium">{fact.value}</dd>
					</div>
				{/each}
			</dl>
		</section>
	{/if}

	{#if top.length}
		<section class="rounded-2xl border bg-card/60 p-4">
			<h2 class="font-heading text-sm font-bold">{t('playlist_info.artists')}</h2>
			<div class="mt-3 flex flex-col gap-3">
				{#each top as artist (artist.id)}
					<a href={artistHref(artist.id)} class="group flex items-center gap-3">
						<div class="h-11 w-11 shrink-0 overflow-hidden rounded-full bg-muted">
							{#if photos[artist.id]}
								<img
									src={thumb(photos[artist.id], 120)}
									alt=""
									loading="lazy"
									class="h-full w-full object-cover object-[center_22%]"
									onerror={coverMissed}
								/>
							{:else}
								<CoverFallback late />
							{/if}
						</div>
						<div class="min-w-0">
							<div class="truncate text-sm font-medium group-hover:underline">{artist.name}</div>
							<div class="text-xs text-muted-foreground">
								{artist.songs === 1
									? t('library.songs_count_one')
									: t('library.songs_count', { count: artist.songs })}
							</div>
						</div>
					</a>
				{/each}
			</div>
		</section>
	{/if}

	{#if others.length}
		<section class="rounded-2xl border bg-card/60 p-4">
			<h2 class="font-heading text-sm font-bold">{t('playlist_info.others')}</h2>
			<div class="mt-3 grid grid-cols-3 gap-3">
				{#each others as item (item.id)}
					<a href={hrefFor(item)} class="group min-w-0" title={item.title}>
						<div class="aspect-square overflow-hidden rounded-lg">
							<PlaylistCover {item} px={96} />
						</div>
						<div class="mt-1.5 truncate text-xs font-medium group-hover:underline">{item.title}</div>
					</a>
				{/each}
			</div>
		</section>
	{/if}
</aside>
