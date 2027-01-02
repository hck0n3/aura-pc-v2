<script lang="ts">
	// Every album the user has of an artist in one place, on that artist's own page: what the shelf
	// of them on the streaming page (`OwnOnArtist`) opens with "See all".
	import type { OwnSource } from '$lib/api';
	import { cardAsk, OwnList } from '$lib/own.svelte';
	import { reveal } from '$lib/reveal.svelte';
	import { t } from '$lib/i18n.svelte';
	import ErrorState from './ErrorState.svelte';
	import MediaCard from './MediaCard.svelte';
	import MediaCardSkeleton from './MediaCardSkeleton.svelte';

	let { artist, source }: { artist: string; source: OwnSource } = $props();
	const albums = new OwnList();
	const ask = (again = false) =>
		albums.ask({ source, view: 'albums', artist, sort: 'year', desc: true }, again);
	$effect(() => void ask());
	const rv = reveal();
	const shown = $derived(rv.count(albums.total));
	$effect(() => albums.want(0, shown));
</script>

{#if albums.failed}
	<ErrorState message={albums.failed} onRetry={() => ask(true)} />
{:else if albums.ready && !albums.total}
	<p class="text-sm text-muted-foreground">{t('common.nothing_here')}</p>
{:else}
	<div class="card-grid content-in">
		{#each { length: albums.ready ? shown : 12 } as _, i (i)}
			{@const line = albums.at(i)}
			{#if typeof line === 'object' && 'card' in line}
				<MediaCard item={line.card.item} own={cardAsk(source, line.card)} cloud={source === 'cloud'} />
			{:else}
				<MediaCardSkeleton />
			{/if}
		{/each}
	</div>
	{#if rv.more(albums.total)}<div {@attach rv.sentinel}></div>{/if}
{/if}
