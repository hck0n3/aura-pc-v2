<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// A show, wherever shows are listed: opens its page, and the heart saves it.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { FavouriteIcon } from '@hugeicons/core-free-icons';
	import type { PodcastShow } from '$lib/api';
	import { podcastHref } from '$lib/podcasts';
	import { isPinned, podcasts, togglePin } from '$lib/podcasts.svelte';
	import { t } from '$lib/i18n.svelte';
	import PodcastCover from './PodcastCover.svelte';

	let { show }: { show: PodcastShow } = $props();

	const saved = $derived(isPinned(show.feedUrl));
</script>

<div class="group relative w-full">
	<a
		href={podcastHref(show.feedUrl)}
		draggable="false"
		class="flex flex-col gap-2 rounded-xl p-2 hover:bg-accent/10"
		title={show.author ? `${show.title} — ${show.author}` : show.title}
	>
		<PodcastCover url={show.artworkUrl} class="w-full rounded-lg" />
		<div class="min-w-0">
			<div class="text-sm font-medium [overflow-wrap:anywhere]" {@attach fitName(show.title)}>{show.title}</div>
			<div class="truncate text-xs text-muted-foreground">{show.author}</div>
		</div>
	</a>
	{#if podcasts.loaded}
		<button
			class="absolute right-3 top-3 flex h-8 w-8 cursor-pointer items-center justify-center rounded-full bg-background/90 shadow-md hover:bg-background group-hover:visible {saved
				? 'text-primary'
				: 'text-foreground on-hover'}"
			aria-pressed={saved}
			aria-label={t('podcasts.save')}
			title={t(saved ? 'podcasts.saved' : 'podcasts.save')}
			onclick={() => togglePin(show)}
		>
			<HugeiconsIcon icon={FavouriteIcon} class="h-4 w-4 {saved ? 'fill-current' : ''}" />
		</button>
	{/if}
</div>
