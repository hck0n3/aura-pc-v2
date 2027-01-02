<script lang="ts">
	import { page } from '$app/state';
	import VideoCard from '$lib/components/VideoCard.svelte';
	import MediaCard from '$lib/components/MediaCard.svelte';
	import MediaCardSkeleton from '$lib/components/MediaCardSkeleton.svelte';
	import ErrorState from '$lib/components/ErrorState.svelte';
	import * as api from '$lib/api';
	import type { BrowseItem, Completion } from '$lib/api';
	import { getCached, putCached } from '$lib/pagecache';
	import { keptUntil } from '$lib/pagekeep';
	import { reveal } from '$lib/reveal.svelte';
	import { some, withShelf } from '$lib/seeall';
	import { asSong } from '$lib/browse';
	import { playVideos } from '$lib/playvideos';
	import { isHidden, seen } from '$lib/hidden.svelte';
	import { t } from '$lib/i18n.svelte';

	let read = $state<BrowseItem[]>([]);
	let loading = $state(true);
	let error = $state<string | null>(null);
	// A browse grid is however many things YouTube sends; reveal it in chunks past a couple of
	// hundred rather than mounting the lot when the page opens.
	const rv = reveal();

	const id = $derived(page.url.searchParams.get('id') ?? '');
	const params = $derived(page.url.searchParams.get('params') ?? undefined);
	/** Set when an artist's shelf opened this list, which is then completed. */
	const artist = $derived(page.url.searchParams.get('artist'));
	/** The list of a hidden artist, opened from their own page, is whole. */
	const items = $derived(isHidden('artist', artist ?? undefined) ? read : seen(read));
	const title = $derived(page.url.searchParams.get('title') ?? 'More');

	async function load(browseId: string, p?: string) {
		const key = `list:${browseId}:${p ?? ''}`;
		const hit = some(getCached<BrowseItem[]>(key));
		if (hit) {
			read = hit;
			rv.reset();
			loading = false;
		} else {
			loading = true;
			read = [];
			rv.reset();
		}
		error = null;
		let shown = !!hit;
		try {
			const asked = api.getBrowseGrid(browseId, p);
			const kept = hit ? null : await keptUntil(key, asked);
			if (kept && some(kept.data) && browseId === id && p === params) {
				read = kept.data;
				loading = false;
				shown = true;
			}
			const fresh = withShelf(await asked, browseId, p);
			if (browseId !== id || p !== params) return; // superseded by navigation
			// A completed list stays up until the next completion has its say, not cut back meanwhile.
			if ((!shown || !artist) && (fresh.length || !shown)) {
				read = fresh;
				rv.reset();
				if (fresh.length) putCached(key, fresh);
			} else if (!fresh.every((i) => i.kind === 'album')) {
				// Only albums are completed: any other list is brought up to date here.
				const have = new Set(read.map((i) => i.id));
				read = [...fresh.filter((i) => !have.has(i.id)), ...read];
			}
			if (artist && !left) {
				run?.stop();
				// What a store added to the shelf is added there again.
				const own = fresh.filter((i) => !i.id.startsWith('AURA-'));
				run = api.completeList(artist, title, own, (all) => {
					if (!all.length) return;
					read = all;
					putCached(key, all);
				});
				// A failure leaves the list as YouTube Music has it.
				run.done.catch(() => {});
			}
		} catch (e) {
			if (browseId !== id || p !== params) return;
			if (!shown) error = String(e);
		} finally {
			if (browseId === id && p === params) loading = false;
		}
	}

	const videos = $derived(items.length > 0 && items.every((i) => i.kind === 'song' && i.isVideo));

	// The page can be gone by the time its first request answers.
	let left = false;
	let run: Completion | undefined;
	$effect(() => {
		if (id) load(id, params);
		return () => run?.stop();
	});
	$effect(() => () => {
		left = true;
	});
</script>

<div class="p-6">
	<h1 class="mb-6 font-heading text-2xl font-bold">{title}</h1>
	{#if loading}
		<div class="card-grid">
			{#each Array(12) as _, i (i)}
				<MediaCardSkeleton />
			{/each}
		</div>
	{:else if error}
		<ErrorState message={error} onRetry={() => load(id, params)} />
	{:else if items.length}
		<div
			class={videos
				? 'content-in grid grid-cols-[repeat(auto-fill,minmax(min(17rem,100%),1fr))] gap-2'
				: 'card-grid content-in'}
		>
			{#each items.slice(0, rv.count(items.length)) as item, i (item.id + item.title)}
				{#if videos}
					<VideoCard {item} onplay={() => playVideos(items.map(asSong), i, title)} />
				{:else}
					<MediaCard {item} />
				{/if}
			{/each}
		</div>
		<!-- Outside the grid, or it would be laid out as a cell. -->
		{#if rv.more(items.length)}<div {@attach rv.sentinel}></div>{/if}
	{:else}
		<p class="text-sm text-muted-foreground">{t('common.nothing_here')}</p>
	{/if}
</div>
