<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// The search page's top result, drawn as the answer rather than as one card among many: the
	// artwork large, the title at display size, a play button that does the right thing for the
	// kind, and the few rows YouTube pairs with it (an artist's hits, a song's other takes).
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { PlayIcon } from '@hugeicons/core-free-icons';
	import PlaylistCover from './PlaylistCover.svelte';
	import CoverFallback from './CoverFallback.svelte';
	import AuraLoader from './AuraLoader.svelte';
	import type { BrowseItem } from '$lib/api';
	import { asSong, openItem, opens, playItem } from '$lib/browse';
	import { openAddToPlaylist, playSong, playback, startRadio } from '$lib/player.svelte';
	import { thumb } from '$lib/thumb';
	import { dropCover, seekCover, songPicture } from '$lib/songcover.svelte';
	import { t } from '$lib/i18n.svelte';
	import ExplicitIcon from './ExplicitIcon.svelte';
	import ItemMenu from './ItemMenu.svelte';
	import TrackRow from './TrackRow.svelte';

	let { item, related = [] }: { item: BrowseItem; related?: BrowseItem[] } = $props();

	const round = $derived(item.kind === 'artist');
	const picture = $derived(item.kind === 'song' ? songPicture(item.id, item.thumbnail) : item.thumbnail);
	// A song's subtitle is its artists alone (it becomes the player bar's line once played), so on
	// its own it doesn't say "song". Every other kind arrives as YouTube wrote it: "Album • …".
	const subtitle = $derived(
		item.kind === 'song'
			? [t('common.song_singular'), item.subtitle].filter(Boolean).join(' • ')
			: item.subtitle
	);
	const rows = $derived(
		related
			.filter((r) => r.kind === 'song')
			.slice(0, 3)
			.map(asSong)
	);

	// MediaCard's retry chain: the sized URL, then the original once, then an icon tile.
	let attempt = $state(0);
	let washOk = $state(true);
	$effect(() => {
		picture; // re-arm when a new search lands a different top result
		attempt = 0;
		washOk = true;
	});
	const sized = $derived(thumb(picture, 400));
	const src = $derived(attempt === 0 ? sized : picture);

	let busy = $state(false);
	async function play() {
		// An artist has nothing to fetch and play in order; its radio is what "play" means here.
		if (item.kind === 'artist') return startRadio('artist', item.id, item.title);
		if (busy) return;
		busy = true;
		try {
			await playItem(item);
		} finally {
			busy = false;
		}
	}
</script>

<div class="relative isolate overflow-hidden rounded-2xl border bg-card" data-ctx>
	<!-- Lit by its own artwork. 96px because blur-2xl throws away everything finer anyway (the same
	     reasoning as HomeHero), and a failed size just leaves the plain card. -->
	{#if picture && washOk}
		<!-- The wash and its fade share one layer (`art-wash` on the wrapper): see HomeHero. -->
		<div class="art-wash pointer-events-none absolute inset-0 -z-10 overflow-hidden" aria-hidden="true">
			<img
				src={thumb(picture, 96)}
				alt=""
				class="absolute inset-0 h-full w-full scale-125 object-cover opacity-60 blur-2xl"
				onerror={() => (washOk = false)}
			/>
			<div class="absolute inset-0 bg-gradient-to-b from-card/30 via-card/75 to-card"></div>
		</div>
	{/if}
	<div class="flex items-center gap-4 p-5">
		<div
			role="button"
			tabindex="0"
			class="flex min-w-0 flex-1 cursor-pointer items-center gap-5"
			data-open={opens(item)}
			onclick={() => openItem(item)}
			onkeydown={(e) => {
				if (e.target !== e.currentTarget) return;
				if (e.key === 'Enter' || e.key === ' ') {
					e.preventDefault();
					openItem(item);
				}
			}}
			title={item.subtitle ? `${item.title} • ${item.subtitle}` : item.title}
		>
			<div
				class="flex h-28 w-28 shrink-0 items-center justify-center overflow-hidden bg-muted shadow-xl {round
					? 'rounded-full'
					: 'rounded-xl'}"
			>
				{#if item.kind === 'playlist'}
					<PlaylistCover {item} px={112} />
				{:else if picture && attempt < 2}
					<img
						{src}
						alt=""
						class="h-full w-full object-cover"
						draggable="false"
						onload={() => item.kind === 'song' && seekCover(asSong(item))}
						onerror={() => {
							if (attempt === 0 && sized !== picture) attempt = 1;
							else if (!dropCover(item.id)) attempt = 2;
						}}
					/>
				{:else}
					<CoverFallback />
				{/if}
			</div>
			<div class="min-w-0 flex-1">
				<div
					class="font-heading text-3xl font-bold leading-tight tracking-tight [overflow-wrap:anywhere]"
					{@attach fitName(item.title, 2)}
				>
					{item.title}
				</div>
				{#if subtitle || item.explicit}
					<div class="mt-2 flex items-center gap-1.5 text-sm text-muted-foreground">
						{#if item.explicit}<ExplicitIcon class="h-3.5 w-3.5 shrink-0" />{/if}
						<span class="truncate">{subtitle}</span>
					</div>
				{/if}
			</div>
		</div>
		<button
			class="flex h-12 w-12 shrink-0 cursor-pointer items-center justify-center rounded-full bg-primary text-primary-foreground shadow-lg transition-transform hover:scale-105 active:scale-95"
			disabled={busy}
			aria-label={item.kind === 'artist' ? t('player.start_radio') : t('player.play')}
			title={item.kind === 'artist' ? t('player.start_radio') : t('player.play')}
			onclick={play}
		>
			{#if busy}
				<AuraLoader class="size-8 text-primary-foreground" />
			{:else}
				<HugeiconsIcon icon={PlayIcon} class="h-5 w-5" />
			{/if}
		</button>
		<ItemMenu
			{item}
			triggerClass="flex h-9 w-9 shrink-0 cursor-pointer items-center justify-center rounded-full text-muted-foreground transition-colors hover:bg-foreground/10 hover:text-foreground"
		/>
	</div>
	{#if rows.length}
		<div class="border-t border-border/60 px-2 py-1.5">
			{#each rows as song, i (song.video_id + ':' + i)}
				<TrackRow
					{song}
					compact
					active={playback.now?.videoId === song.video_id}
					onplay={() => playSong(song)}
					onAdd={() => openAddToPlaylist(song)}
				/>
			{/each}
		</div>
	{/if}
</div>
