<script lang="ts">
	// What the user has of an artist in their own files, on the artist's streaming page: the albums
	// where there are some, else the songs.
	import { goto } from '$app/navigation';
	import { CloudIcon, ComputerIcon } from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import type { OwnSource } from '$lib/api';
	import { cardAsk, OwnList } from '$lib/own.svelte';
	import { t } from '$lib/i18n.svelte';
	import { openAddToPlaylist, playback } from '$lib/player.svelte';
	import MediaCard from './MediaCard.svelte';
	import SectionHeading from './SectionHeading.svelte';
	import TrackRow from './TrackRow.svelte';

	let { name, source }: { name: string; source: OwnSource } = $props();
	const id = $derived(api.LOCAL_ARTIST_PREFIX + name);
	const albums = new OwnList();
	const songs = new OwnList();
	$effect(() => {
		albums.ask({ source, view: 'albums', artist: id, sort: 'year', desc: true });
		songs.ask({ source, view: 'songs', artist: id, sort: 'plays', desc: true });
	});

	let width = $state(0);
	const per = $derived(Math.max(3, Math.floor((width + 24) / 176)));
	const columns = $derived(width >= 1000 ? 3 : width >= 620 ? 2 : 1);
	/** A shelf of one is no shelf. */
	const covers = $derived(albums.total > 2);
	const most = $derived(covers ? per : Math.min(2, Math.floor(songs.total / columns)) * columns);
	const list = $derived(covers ? albums : songs);
	const lines = $derived(Array.from({ length: Math.min(most, list.total) }, (_, i) => list.at(i)));
	const title = $derived(
		source === 'cloud'
			? covers
				? t('own.albums_cloud')
				: t('own.in_cloud')
			: covers
				? t('own.albums_computer')
				: t('own.in_computer')
	);
	const ready = $derived(albums.ready && songs.ready && songs.total > 1 && lines.length > 0);
</script>

<div bind:clientWidth={width} class={ready ? '' : '-mt-8'}>
	{#if ready}
		<SectionHeading
			{title}
			icon={source === 'cloud' ? CloudIcon : ComputerIcon}
			onMore={() => goto(`/album/${encodeURIComponent(id)}${covers ? `?albums=${source}` : ''}`)}
		/>
		<div
			class="grid {covers ? '-mx-2 gap-2' : 'gap-x-6'}"
			style="grid-template-columns:repeat({covers ? per : columns},minmax(0,1fr))"
		>
			{#each lines as line, i (i)}
				{#if typeof line !== 'object'}
					<div class="h-14"></div>
				{:else if 'card' in line}
					<MediaCard item={line.card.item} own={cardAsk(source, line.card)} cloud={source === 'cloud'} />
				{:else}
					{@const { song } = line.song}
					<TrackRow
						{song}
						compact
						index={i}
						note={source === 'cloud' ? t('source.cloud') : undefined}
						active={playback.now?.videoId === song.video_id}
						onplay={() => songs.play(i, false, name)}
						onAdd={() => openAddToPlaylist(song)}
					/>
				{/if}
			{/each}
		</div>
	{/if}
</div>
