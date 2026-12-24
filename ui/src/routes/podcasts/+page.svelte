<script lang="ts">
	// Podcasts: the catalogue, or one show when the address names its feed. Two views on one route,
	// keyed so that going from a show to another starts clean.
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import PodcastCatalogue from '$lib/components/PodcastCatalogue.svelte';
	import PodcastShowView from '$lib/components/PodcastShowView.svelte';
	import { watchPodcasts } from '$lib/podcasts.svelte';

	const feed = $derived(page.url.searchParams.get('feed'));

	onMount(watchPodcasts);
</script>

{#key feed}
	{#if feed}
		<PodcastShowView {feed} />
	{:else}
		<PodcastCatalogue />
	{/if}
{/key}
