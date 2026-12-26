<script lang="ts">
	// The user's own music, from this disk (`LocalMusic`) or their cloud (`CloudMusic`), as albums,
	// artists and songs, with one filter over the three.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { PlayIcon, ShuffleIcon } from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import * as Tabs from '$lib/components/ui/tabs';
	import MediaCard from './MediaCard.svelte';
	import TrackFilter from './TrackFilter.svelte';
	import TrackRow from './TrackRow.svelte';
	import TrackColumns, { ListColumns } from './TrackColumns.svelte';
	import * as api from '$lib/api';
	import { seen } from '$lib/hidden.svelte';
	import { indexCards, indexSongs, match } from '$lib/localsearch';
	import { t } from '$lib/i18n.svelte';
	import { openAddToPlaylist, openPlayer, playback } from '$lib/player.svelte';

	const given: {
		songs: api.SongItem[];
		albums: api.BrowseItem[];
		artists: api.BrowseItem[];
		/** What the queue panel calls it. */
		source: string;
		/** What to say when nothing matches the filter. */
		nothing: (query: string) => string;
	} = $props();

	const all = $derived({
		songs: seen(given.songs),
		albums: seen(given.albums),
		artists: seen(given.artists)
	});

	let view = $state('albums');
	// A local collection can be thousands of files, and WebKitGTK does not enjoy thousands of rows.
	// Render a page at a time — Play all and Shuffle still take every song in the list.
	const PAGE = 100;
	let shown = $state(PAGE);

	// Filtering the collection. It is all in memory already, so this is a scan and not a request:
	// no debounce, no loading state, the lists narrow as you type. The one cost worth dodging is
	// Svelte's — the lists are `$state`, so reading `song.title` for thousands of songs on every
	// keystroke goes through as many proxy traps — so `localsearch.ts` flattens the text into plain
	// strings once per library change and each keystroke scans those. Reading `ix` at all is behind
	// the empty-query check below, so a library nobody searches never pays for the pass.
	let query = $state('');
	const ix = $derived({
		songs: indexSongs(all.songs),
		albums: indexCards(all.albums),
		artists: indexCards(all.artists)
	});
	const q = $derived(query.trim());
	const songs = $derived(q ? match(ix.songs, q) : all.songs);
	const albums = $derived(q ? match(ix.albums, q) : all.albums);
	const artists = $derived(q ? match(ix.artists, q) : all.artists);

	$effect(() => {
		q; // a narrower list starts from the first page again
		shown = PAGE;
	});

	// Same shape as the playlist page and home: one page per approach to the bottom. Nothing is
	// fetched here (the whole library is already in memory), so this only grows how much of it is
	// rendered — no loading state, nothing that can fail.
	function sentinel(node: HTMLElement) {
		const io = new IntersectionObserver(([e]) => e.isIntersecting && (shown += PAGE), {
			rootMargin: '600px 0px'
		});
		io.observe(node);
		return () => io.disconnect();
	}
	const nowId = $derived(playback.now?.videoId);
	// The song list as one queue: what the Play/Shuffle buttons above it do. Not a `playFrom`:
	// there's no page behind "the music on this disk", so it has no business landing in recents or
	// the sidebar's last-played order.
	//
	// The filtered list, not the whole library: Play all plays what the list shows.
	function playAll(shuffle: boolean) {
		if (!songs.length) return;
		openPlayer();
		api.playPlaylist(songs, null, undefined, given.source, shuffle);
	}

	const cols = new ListColumns(() => songs);
</script>

<Tabs.Root bind:value={view}>
	<!-- Above the tabs, so they are there on Albums and Artists too (#95): Local opens on Albums. -->
	<div class="mb-3 flex gap-2">
		<Button
			size="sm"
			class="gap-2 rounded-full"
			disabled={!songs.length}
			onclick={() => playAll(false)}
		>
			<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" /> {t('common.play_all')}
		</Button>
		<Button
			size="sm"
			variant="outline"
			class="gap-2 rounded-full"
			disabled={!songs.length}
			onclick={() => playAll(true)}
		>
			<HugeiconsIcon icon={ShuffleIcon} class="h-4 w-4" /> {t('common.shuffle')}
		</Button>
	</div>
	<!-- The counts follow the filter, so the tabs say where the matches are. -->
	<div class="mb-4 flex flex-wrap items-center justify-between gap-3">
		<Tabs.List>
			<Tabs.Trigger value="albums">{t('local.albums_count', { count: albums.length })}</Tabs.Trigger>
			<Tabs.Trigger value="artists">{t('local.artists_count', { count: artists.length })}</Tabs.Trigger>
			<Tabs.Trigger value="songs">{t('local.songs_count', { count: songs.length })}</Tabs.Trigger>
		</Tabs.List>
		<TrackFilter bind:value={query} placeholder={t('common.search_your_music')} />
	</div>
	{#if q && !songs.length && !albums.length && !artists.length}
		<p class="text-sm text-muted-foreground">{given.nothing(q)}</p>
	{/if}
	<!-- Gated on `view`: bits-ui hides an inactive panel rather than unmounting it, so all three
	     views of the same collection would be built on every visit. -->
	<Tabs.Content value="albums">
		{#if view === 'albums'}
			<div class="card-grid content-in">
				{#each albums as album (album.id)}
					<MediaCard item={album} />
				{/each}
			</div>
		{/if}
	</Tabs.Content>
	<Tabs.Content value="artists">
		{#if view === 'artists'}
			<div class="card-grid content-in">
				{#each artists as artist (artist.id)}
					<MediaCard item={artist} />
				{/each}
			</div>
		{/if}
	</Tabs.Content>
	<Tabs.Content value="songs">
		{#if view === 'songs'}
			<div class="content-in" bind:clientWidth={cols.px}>
				<TrackColumns available={cols.available} columns={cols.shown} />
				{#each songs.slice(0, shown) as song, i (song.video_id)}
					<TrackRow
						{song}
						index={i}
						lazy
						columns={cols.shown}
						active={song.video_id === nowId}
						onplay={() => {
							openPlayer();
							api.playPlaylist(songs, i, undefined, given.source);
						}}
						onAdd={() => openAddToPlaylist(song)}
					/>
				{/each}
			</div>
			{#if songs.length > shown}
				<div {@attach sentinel}></div>
			{/if}
		{/if}
	</Tabs.Content>
</Tabs.Root>
