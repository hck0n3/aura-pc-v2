<script lang="ts">
	// One way back into the user's own music, above its list (`SHELVES` in own.svelte.ts): what was
	// played last, what is new, what is liked. Not there until it has enough to fill its place.
	import type { OwnSource } from '$lib/api';
	import { songCard } from '$lib/browse';
	import { cardAsk, OwnList, ownMusic, type OwnShelf } from '$lib/own.svelte';
	import MediaCard from './MediaCard.svelte';
	import SectionHeading from './SectionHeading.svelte';
	import TrackRow from './TrackRow.svelte';
	import { openAddToPlaylist, playback } from '$lib/player.svelte';

	let { source, shelf, width }: { source: OwnSource; shelf: OwnShelf; width: number } = $props();
	const music = $derived(ownMusic[source]);
	const list = new OwnList();
	let seen = -1;
	$effect(() => {
		const again = music.stale !== seen;
		seen = music.stale;
		const { view, mark, sort } = shelf;
		list.ask({ source, view, mark, sort, desc: true }, again);
	});

	const per = $derived(Math.max(3, Math.floor((width + 24) / 176)));
	const columns = $derived(width >= 1000 ? 3 : width >= 620 ? 2 : 1);
	/** Whole rows only: a line of covers, or as many songs as fill the columns. */
	const most = $derived(
		shelf.covers ? per : Math.min(4, Math.floor(list.total / columns)) * columns
	);
	const enough = $derived(
		list.total >= (shelf.covers ? Math.min(per, 5) : Math.max(3, columns))
	);
	const lines = $derived(Array.from({ length: Math.min(most, list.total) }, (_, i) => list.at(i)));

	const title = $derived(shelf.title());
	function open() {
		if (shelf.view === 'albums') music.show('albums', shelf.sort);
		else music.enter({ name: title, mark: shelf.mark, sort: shelf.sort });
	}
	const play = (i: number) => list.play(i, false, title);
</script>

{#if width && list.ready && enough}
	<section class="mb-8">
		<SectionHeading {title} onMore={open} />
		<div
			class="grid {shelf.covers ? '-mx-2 gap-2' : 'gap-x-6'}"
			style="grid-template-columns:repeat({shelf.covers ? per : columns},minmax(0,1fr))"
		>
			{#each lines as line, i (i)}
				{#if typeof line !== 'object'}
					<div class="h-14"></div>
				{:else if 'card' in line}
					<MediaCard item={line.card.item} own={cardAsk(source, line.card)} />
				{:else if shelf.covers}
					{@const { song } = line.song}
					<MediaCard item={{ ...songCard(song), thumbnail: song.thumbnail }} onplay={() => play(i)} />
				{:else}
					{@const { song } = line.song}
					<TrackRow
						{song}
						compact
						index={i}
						active={playback.now?.videoId === song.video_id}
						onplay={() => play(i)}
						onAdd={() => openAddToPlaylist(song)}
					/>
				{/if}
			{/each}
		</div>
	</section>
{/if}
