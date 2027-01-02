<script lang="ts">
	// A playlist's cover as Aura draws it on Android (`AuraFramedArt`): a colour of its own, its picture
	// in front of two tilted, dimmed copies of itself, and Aura's mark in the corner. The proportions are
	// shares of the side, so it is the same drawing in a 40px row and on the playlist's page. Nothing
	// moves, and the three pictures are one download and one decode.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { FavouriteIcon, ListRestartIcon } from '@hugeicons/core-free-icons';
	import AuraRings from './AuraRings.svelte';
	import CoverFallback from './CoverFallback.svelte';
	import { LIKED_MUSIC_ID, ON_REPEAT_ID } from '$lib/api';
	import type { BrowseItem } from '$lib/api';
	import { groundOf, isCollage, firstCover, knownCollage, maybeCollage } from '$lib/playlistcover';
	import { thumb } from '$lib/thumb';

	let {
		item,
		px = 200
	}: {
		item: Pick<BrowseItem, 'id'> & { thumbnail?: string | null };
		/** The slot's size, in CSS pixels. */
		px?: number;
	} = $props();

	const emblem = $derived(
		item.id === ON_REPEAT_ID ? ListRestartIcon : item.id === LIKED_MUSIC_ID ? FavouriteIcon : null
	);
	const cover = $derived(firstCover(item.thumbnail));

	// Undefined until YouTube's picture is known to be one cover or four: drawing it before would show
	// the grid for a moment.
	let told = $state.raw<{ url: string; quarter: boolean }>();
	const quarter = $derived(
		!cover || !maybeCollage(cover)
			? false
			: told?.url === cover
				? told.quarter
				: knownCollage(cover)
	);
	$effect(() => {
		const url = cover;
		if (!url || quarter !== undefined) return;
		let gone = false;
		isCollage(url).then((yes) => {
			if (!gone) told = { url, quarter: yes };
		});
		return () => (gone = true);
	});

	const sharp = $derived(px * 2);
	const sized = $derived(thumb(cover, quarter ? sharp * 2 : sharp));
	// The CDN doesn't have every size: the address as it came is the second try (see MediaCard).
	let attempt = $state(0);
	$effect(() => {
		cover;
		attempt = 0;
	});
	const src = $derived(attempt === 0 ? sized : attempt === 1 ? cover : undefined);
	const missed = () => (attempt = attempt === 0 && sized !== cover ? 1 : 2);
</script>

{#snippet picture()}
	{#if src && quarter !== undefined}
		<img
			{src}
			alt=""
			loading="lazy"
			draggable="false"
			onerror={missed}
			class="absolute left-0 top-0 max-w-none object-cover {quarter ? 'h-[200%] w-[200%]' : 'h-full w-full'}"
		/>
	{:else if !src}
		<CoverFallback class="absolute inset-0" />
	{/if}
{/snippet}

<div
	class="relative h-full w-full overflow-hidden rounded-[inherit]"
	style:background={groundOf(item.id)}
	data-playlist-cover
>
	{#each emblem ? [0] : [-1, 1, 0] as turn (turn)}
		<div
			class="absolute inset-[11%] overflow-hidden rounded-[3.8%] bg-black/20"
			style:transform={turn
				? `translateX(${turn * 7.7}%) rotate(${turn * 8}deg) scale(.94)`
				: undefined}
		>
			{#if emblem}
				<div class="grid h-full w-full place-items-center text-white">
					<HugeiconsIcon icon={emblem} class="h-1/2 w-1/2" />
				</div>
			{:else}
				{@render picture()}
			{/if}
			{#if turn}<div class="absolute inset-0 bg-black/45"></div>{/if}
		</div>
	{/each}
	<AuraRings class="absolute right-0 top-0 h-[15%] w-[15%] text-white" />
	<div class="absolute inset-0 rounded-[inherit] shadow-[inset_0_0_0_1px_rgb(255_255_255/.16)]"></div>
</div>
