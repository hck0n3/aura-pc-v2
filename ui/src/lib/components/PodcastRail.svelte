<script lang="ts">
	// A row of shows that slides sideways.
	import type { IconSvgElement } from '@hugeicons/svelte';
	import type { PodcastShow } from '$lib/api';
	import PodcastCard from './PodcastCard.svelte';
	import SectionHeading from './SectionHeading.svelte';

	let {
		title,
		icon,
		shows,
		onMore
	}: {
		title: string;
		icon?: IconSvgElement;
		shows: PodcastShow[];
		onMore?: () => void;
	} = $props();
</script>

<section>
	<SectionHeading {title} {icon} {onMore} />
	<div class="rail flex gap-2 overflow-x-auto pb-2">
		{#each shows as show (show.feedUrl)}
			<div class="w-40 shrink-0"><PodcastCard {show} /></div>
		{/each}
	</div>
</section>
