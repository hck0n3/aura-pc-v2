<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// A music video: its own wide frame, the title and the artists under it.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { PlayIcon } from '@hugeicons/core-free-icons';
	import type { BrowseItem } from '$lib/api';
	import { isMissingThumb, thumb } from '$lib/thumb';
	import { setDragItem } from '$lib/dnd';
	import { playback } from '$lib/player.svelte';
	import { t } from '$lib/i18n.svelte';
	import CoverFallback from './CoverFallback.svelte';
	import ItemMenu from './ItemMenu.svelte';

	let { item, onplay }: { item: BrowseItem; onplay: () => void } = $props();

	let missed = $state(false);
	$effect(() => {
		item.thumbnail;
		missed = false;
	});
	const src = $derived(missed ? undefined : thumb(item.thumbnail, 640));
	const active = $derived(playback.now?.videoId === item.id);
</script>

<div class="group relative w-full rounded-xl p-2 transition-colors hover:bg-accent/10" data-ctx>
	<div
		class="cursor-pointer"
		role="button"
		tabindex="0"
		aria-label={item.title}
		draggable="true"
		ondragstart={(e) => setDragItem(e, item)}
		onclick={onplay}
		onkeydown={(e) => {
			if (e.target !== e.currentTarget) return;
			if (e.key === 'Enter' || e.key === ' ') {
				e.preventDefault();
				onplay();
			}
		}}
	>
		<div class="relative mb-2 aspect-video w-full overflow-hidden rounded-lg bg-muted">
			{#if src}
				<img
					{src}
					alt=""
					class="h-full w-full object-cover"
					loading="lazy"
					draggable="false"
					onload={(e) => (missed = isMissingThumb(e))}
					onerror={() => (missed = true)}
				/>
			{:else}
				<CoverFallback />
			{/if}
			<span
				class="absolute bottom-2 left-2 flex h-9 w-9 items-center justify-center rounded-full bg-primary text-primary-foreground shadow-lg"
			>
				<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" />
			</span>
			{#if item.duration}
				<span
					class="absolute bottom-2 right-2 rounded bg-background/90 px-1.5 py-0.5 text-[0.6875rem] font-medium tabular-nums"
					>{item.duration}</span
				>
			{/if}
		</div>
		<div
			class="text-sm font-medium [overflow-wrap:anywhere] {active ? 'text-primary' : ''}"
			{@attach fitName(item.title, 2)}
		>
			{item.title}
		</div>
		{#if item.subtitle}
			<div class="truncate text-xs text-muted-foreground">{item.subtitle}</div>
		{/if}
	</div>
	<ItemMenu
		{item}
		triggerClass="absolute right-4 top-4 flex h-8 w-8 items-center justify-center rounded-full bg-background/90 text-foreground opacity-0 shadow-md transition hover:bg-background focus-visible:shown group-hover:shown cursor-pointer"
	/>
</div>
