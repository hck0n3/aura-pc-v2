<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// Under a playlist's tracks, as `AlbumPanel` is under an album's: whose songs it holds, and the
	// listener's other playlists. A card with nothing to say isn't there.
	import * as api from '$lib/api';
	import type { BrowseItem } from '$lib/api';
	import { hrefFor } from '$lib/browse';
	import { t } from '$lib/i18n.svelte';
	import { getCached, putCached } from '$lib/pagecache';
	import type { topArtists } from '$lib/playlistfacts';
	import { artistHref } from '$lib/podcasts';
	import { thumb } from '$lib/thumb';
	import { coverMissed } from '$lib/cover';
	import CoverFallback from './CoverFallback.svelte';
	import PlaylistCover from './PlaylistCover.svelte';

	let { artists: top, others }: { artists: ReturnType<typeof topArtists>; others: BrowseItem[] } =
		$props();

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
</script>

<div class="content-in grid gap-4 {top.length && others.length ? 'lg:grid-cols-[20rem_minmax(0,1fr)]' : ''}">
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
						<div class="min-w-0 flex-1">
							<div class="text-sm font-medium group-hover:underline [overflow-wrap:anywhere]" {@attach fitName(artist.name)}>{artist.name}</div>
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
			<div class="mt-3 grid grid-cols-3 gap-4 sm:grid-cols-6">
				{#each others as item (item.id)}
					<a href={hrefFor(item)} class="group min-w-0" title={item.title}>
						<div class="aspect-square overflow-hidden rounded-lg">
							<PlaylistCover {item} px={200} />
						</div>
						<div class="mt-1.5 text-xs font-medium group-hover:underline [overflow-wrap:anywhere]" {@attach fitName(item.title)}>{item.title}</div>
					</a>
				{/each}
			</div>
		</section>
	{/if}
</div>
