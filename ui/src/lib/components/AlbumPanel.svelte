<script lang="ts">
	// Beside an album's tracks: the album's own facts, who made it, and their other records. Only what
	// is known gets a line, and a card with nothing to say isn't there.
	import * as api from '$lib/api';
	import type { AlbumPage, ArtistPage, BrowseItem, SongItem } from '$lib/api';
	import { downloads } from '$lib/downloads.svelte';
	import { currentLocale, t } from '$lib/i18n.svelte';
	import { getCached, putCached } from '$lib/pagecache';
	import { isLiked } from '$lib/player.svelte';
	import { hrefFor } from '$lib/browse';
	import { artistHref } from '$lib/podcasts';
	import { listened, tagOf } from '$lib/stats';
	import { thumb } from '$lib/thumb';
	import { coverMissed } from '$lib/cover';
	import CoverFallback from './CoverFallback.svelte';

	let {
		id,
		album,
		genre,
		released
	}: {
		id: string;
		album: AlbumPage;
		genre?: string;
		/** `YYYY-MM-DD`. */
		released?: string | null;
	} = $props();

	const OTHERS = 6;

	const seconds = (s: SongItem) =>
		/^[\d:]+$/.test(s.duration ?? '')
			? s.duration!.split(':').reduce((sum, part) => sum * 60 + Number(part), 0)
			: 0;
	const length = $derived(album.items.reduce((sum, s) => sum + seconds(s), 0));
	const date = $derived.by(() => {
		// Midday, so no time zone moves the day.
		const at = released ? new Date(`${released}T12:00:00`) : null;
		return at && !Number.isNaN(at.getTime())
			? new Intl.DateTimeFormat(tagOf(currentLocale.id), { dateStyle: 'long' }).format(at)
			: album.items.find((i) => i.year)?.year;
	});
	const online = $derived(!api.isLocalId(id));
	const part = (count: number) => t('album_info.of', { count, total: album.items.length });
	const facts = $derived(
		[
			{ label: t('album_info.released'), value: date },
			{ label: t('columns.genre'), value: genre },
			{ label: t('album_info.tracks'), value: album.continuation ? '' : String(album.items.length) },
			{
				label: t('album_info.length'),
				value: album.continuation || !length ? '' : listened(length, tagOf(currentLocale.id))
			},
			{ label: t('album_info.favourites'), value: online ? part(album.items.filter(isLiked).length) : '' },
			{
				label: t('album_info.downloaded'),
				value: online
					? part(
							album.items.filter((s) => downloads.any(s.video_id)?.status === 'done').length
						)
					: ''
			}
		].filter((f) => f.value)
	);

	let artist = $state.raw<ArtistPage | null>(null);
	$effect(() => {
		const who = album.artistId;
		artist = null;
		if (!who || api.isLocalId(who)) return;
		// The artist page's own cache: opening it from here is instant, and the other way round.
		const hit = getCached<ArtistPage>(`artist:${who}`);
		if (hit) return void (artist = hit);
		let gone = false;
		api.getArtist(who)
			.then((page) => {
				putCached(`artist:${who}`, page);
				if (!gone) artist = page;
			})
			.catch(() => {}); // the album is whole without it
		return () => (gone = true);
	});
	const photo = $derived(artist?.avatar ?? artist?.thumbnail ?? album.artistThumbnail);
	const others = $derived.by(() => {
		const seen = new Set([id]);
		const out: BrowseItem[] = [];
		for (const item of artist?.sections.flatMap((s) => s.items) ?? []) {
			if (item.kind !== 'album' || seen.has(item.id) || item.title === album.title) continue;
			seen.add(item.id);
			out.push(item);
		}
		return out.slice(0, OTHERS);
	});
</script>

<!-- One pane over the cover's own colours. 96px: the blur throws away every detail anyway. -->
<aside
	class="relative isolate flex flex-col divide-y divide-border overflow-hidden rounded-3xl border bg-card/60"
>
	{#if album.thumbnail}
		<div class="pointer-events-none absolute inset-0 -z-10 overflow-hidden" aria-hidden="true">
			<img
				src={thumb(album.thumbnail, 96)}
				alt=""
				class="h-full w-full scale-125 object-cover opacity-55 blur-3xl"
			/>
			<div class="absolute inset-0 bg-background/45"></div>
		</div>
	{/if}
	<section class="p-4">
		<h2 class="font-heading text-sm font-bold">{t('album_info.about')}</h2>
		<dl class="mt-3 flex flex-col gap-2.5 text-sm">
			{#each facts as fact (fact.label)}
				<div class="flex items-baseline justify-between gap-4">
					<dt class="shrink-0 text-muted-foreground">{fact.label}</dt>
					<dd class="min-w-0 text-right font-medium">{fact.value}</dd>
				</div>
			{/each}
		</dl>
	</section>

	{#if album.artistId && artist}
		<section class="overflow-hidden">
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
		<section class="p-4">
			<h2 class="font-heading text-sm font-bold">
				{t('album_info.more', { artist: artist?.name ?? album.artist ?? '' })}
			</h2>
			<div class="mt-3 grid grid-cols-3 gap-3">
				{#each others as item (item.id)}
					<a href={hrefFor(item)} class="group min-w-0" title={item.title}>
						<div class="aspect-square overflow-hidden rounded-lg bg-muted">
							{#if item.thumbnail}
								<img
									src={thumb(item.thumbnail, 200)}
									alt=""
									loading="lazy"
									class="h-full w-full object-cover"
									onerror={coverMissed}
								/>
							{:else}
								<CoverFallback />
							{/if}
						</div>
						<div class="mt-1.5 truncate text-xs font-medium group-hover:underline">{item.title}</div>
						{#if item.subtitle}
							<div class="truncate text-[11px] text-muted-foreground">{item.subtitle}</div>
						{/if}
					</a>
				{/each}
			</div>
		</section>
	{/if}
</aside>
