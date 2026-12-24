<script lang="ts">
	// A podcast's cover. They come from hosts all over the web, so a dead one is ordinary: it falls
	// back to the podcast glyph instead of the browser's broken picture.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { PodcastIcon } from '@hugeicons/core-free-icons';

	let { url, class: cls = '' }: { url: string; class?: string } = $props();

	let failed = $state('');
</script>

<div
	class="relative flex aspect-square shrink-0 items-center justify-center overflow-hidden bg-muted {cls}"
>
	<HugeiconsIcon icon={PodcastIcon} class="size-2/5 text-muted-foreground/30" />
	{#if url && failed !== url}
		<img
			src={url}
			alt=""
			class="absolute inset-0 h-full w-full object-cover"
			loading="lazy"
			decoding="async"
			draggable="false"
			onerror={() => (failed = url)}
		/>
	{/if}
</div>
