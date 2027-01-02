<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// Under an album's tracks: who made it, and their other records. The page is whole without either.
	import type { AlbumPage, ArtistPage, BrowseItem } from '$lib/api';
	import { t } from '$lib/i18n.svelte';
	import { hrefFor } from '$lib/browse';
	import { artistHref } from '$lib/podcasts';
	import { thumb } from '$lib/thumb';
	import { coverMissed } from '$lib/cover';
	import CoverFallback from './CoverFallback.svelte';

	let {
		album,
		artist,
		others
	}: {
		album: AlbumPage;
		artist: ArtistPage;
		others: BrowseItem[];
	} = $props();

	const photo = $derived(artist.avatar ?? artist.thumbnail ?? album.artistThumbnail);
</script>

<div class="content-in grid gap-4 {others.length ? 'lg:grid-cols-[20rem_minmax(0,1fr)]' : 'max-w-xl'}">
	{#if album.artistId}
		<section class="overflow-hidden rounded-2xl border bg-card/60">
			<a href={artistHref(album.artistId)} class="group block">
				{#if photo}
					<div class="relative h-40 overflow-hidden">
						<img
							src={thumb(photo, 720)}
							alt=""
							class="absolute inset-0 h-full w-full object-cover object-[center_25%] [mask-image:linear-gradient(#000_45%,transparent)]"
							onerror={coverMissed}
						/>
					</div>
				{/if}
				<div class="px-4 {photo ? '-mt-6' : 'pt-4'} relative">
					<div class="text-xs font-medium text-muted-foreground">{t('album_info.artist')}</div>
					<div class="font-heading text-lg font-bold group-hover:underline">{artist.name ?? album.artist}</div>
				</div>
			</a>
			<div class="px-4 pb-4 pt-1">
				{#if artist.monthlyListeners || artist.subscribers}
					<p class="text-xs text-muted-foreground">{artist.monthlyListeners ?? artist.subscribers}</p>
				{/if}
				{#if artist.description}
					<p class="mt-2 line-clamp-4 text-sm text-foreground/80">{artist.description}</p>
				{/if}
				<a
					href={artistHref(album.artistId)}
					class="mt-3 inline-block text-sm font-semibold text-primary hover:underline"
				>
					{t('album_info.go_artist')}
				</a>
			</div>
		</section>
	{/if}

	{#if others.length}
		<section class="rounded-2xl border bg-card/60 p-4">
			<h2 class="font-heading text-sm font-bold">
				{t('album_info.more', { artist: artist.name ?? album.artist ?? '' })}
			</h2>
			<div class="mt-3 grid grid-cols-3 gap-4 sm:grid-cols-6">
				{#each others as item (item.id)}
					<a href={hrefFor(item)} class="group min-w-0" title={item.title}>
						<div class="aspect-square overflow-hidden rounded-lg bg-muted">
							{#if item.thumbnail}
								<img
									src={thumb(item.thumbnail, 400)}
									alt=""
									loading="lazy"
									class="h-full w-full object-cover"
									onerror={coverMissed}
								/>
							{:else}
								<CoverFallback />
							{/if}
						</div>
						<div class="mt-1.5 text-xs font-medium group-hover:underline [overflow-wrap:anywhere]" {@attach fitName(item.title)}>{item.title}</div>
						{#if item.subtitle}
							<div class="truncate text-[11px] text-muted-foreground">{item.subtitle}</div>
						{/if}
					</a>
				{/each}
			</div>
		</section>
	{/if}
</div>
