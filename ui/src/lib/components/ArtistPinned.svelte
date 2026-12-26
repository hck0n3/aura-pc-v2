<script lang="ts">
	// One release of the artist's singled out above their shelves: the latest one with its year, or
	// one of Apple Music's essential albums with its line about it.
	import type { BrowseItem } from '$lib/api';
	import { openItem, opens } from '$lib/browse';
	import { thumb } from '$lib/thumb';
	import PlaylistCover from './PlaylistCover.svelte';
	import CoverFallback from './CoverFallback.svelte';
	import ExplicitIcon from './ExplicitIcon.svelte';

	let { item, above, below }: { item: BrowseItem; above?: string; below?: string | null } =
		$props();
	let failed = $state(false);
	$effect(() => {
		item.thumbnail; // re-arm when another release takes the place
		failed = false;
	});
</script>

<button
	class="flex w-full cursor-pointer items-center gap-4 rounded-xl bg-muted/40 p-3 text-left transition-colors hover:bg-accent/10"
	data-open={opens(item)}
	onclick={() => openItem(item)}
	title={item.title}
>
	<div class="relative h-24 w-24 shrink-0 overflow-hidden rounded-lg bg-muted">
		{#if item.kind === 'playlist'}
			<PlaylistCover {item} px={96} />
		{:else}
		<div class="absolute inset-0"><CoverFallback late={!!item.thumbnail && !failed} /></div>
		{#if item.thumbnail && !failed}
			<img
				src={thumb(item.thumbnail, 200)}
				alt=""
				class="relative h-full w-full object-cover"
				loading="lazy"
				draggable="false"
				onerror={() => (failed = true)}
			/>
		{/if}
		{/if}
	</div>
	<div class="min-w-0">
		{#if above}<p class="text-xs text-muted-foreground">{above}</p>{/if}
		<p class="flex items-center gap-1.5 font-semibold">
			<span class="min-w-0 [overflow-wrap:anywhere]">{item.title}</span>
			{#if item.explicit}<ExplicitIcon class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />{/if}
		</p>
		{#if below}<p class="mt-1 line-clamp-3 text-sm text-muted-foreground">{below}</p>{/if}
	</div>
</button>
