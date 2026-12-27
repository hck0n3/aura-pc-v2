<script module lang="ts">
	/** The table's columns at a width: what there is room for, and the grid that lines them up. */
	export function tableAt(px: number, songs: number) {
		const artist = px >= 620;
		const album = px >= 780;
		const quality = px >= 520;
		const year = px >= 940;
		const genre = px >= 1080;
		const grid = [
			`${songs > 99_999 ? 3.25 : 2.5}rem 2.5rem minmax(0,2.3fr)`,
			artist && 'minmax(0,1.5fr)',
			album && 'minmax(0,1.9fr)',
			year && '3.5rem',
			genre && 'minmax(0,1.1fr)',
			quality && '6.5rem',
			'3.5rem 1.75rem 2rem'
		];
		return { artist, album, quality, year, genre, grid: grid.filter(Boolean).join(' ') };
	}
	export type Table = ReturnType<typeof tableAt>;
</script>

<script lang="ts">
	// One song of the user's own music, with what a file can say of itself (`OwnBrowse.svelte`).
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		CheckmarkCircle02Icon,
		CloudDownloadIcon,
		FavouriteIcon,
		PauseIcon,
		PlayIcon,
		VolumeHighIcon
	} from '@hugeicons/core-free-icons';
	import { goto } from '$app/navigation';
	import type { OwnSong } from '$lib/api';
	import { coverMissed } from '$lib/cover';
	import { fitRow } from '$lib/fittitle.svelte';
	import { t } from '$lib/i18n.svelte';
	import { openOwnAlbum } from '$lib/ownlinks';
	import { many } from '$lib/own.svelte';
	import { isLiked, openAddToPlaylist, playback, toggleRating } from '$lib/player.svelte';
	import { thumb } from '$lib/thumb';
	import { Checkbox } from './ui/checkbox';
	import ArtistLine from './ArtistLine.svelte';
	import CoverFallback from './CoverFallback.svelte';
	import TrackMenu from './TrackMenu.svelte';

	let {
		row,
		index,
		table,
		picked,
		onplay
	}: {
		row: OwnSong;
		index: number;
		table: Table;
		/** Songs are being picked, and whether this is one of them. */
		picked?: boolean;
		onplay: (e: MouseEvent | KeyboardEvent) => void;
	} = $props();
	const song = $derived(row.song);
	const liked = $derived(isLiked(song));
	const active = $derived(playback.now?.videoId === song.video_id);
</script>

<!-- Every row is one height and none animates: see TrackRow and docs/UI-PERFORMANCE.md. -->
<div
	role="button"
	tabindex="0"
	data-ctx
	aria-label="{t('player.play')} {song.title}"
	class="group grid h-14 cursor-pointer items-center gap-3 rounded-lg px-2 text-xs text-muted-foreground hover:bg-accent/10 {active || picked
		? 'bg-accent/10'
		: ''}"
	aria-pressed={picked}
	style="grid-template-columns:{table.grid}"
	onclick={onplay}
	onkeydown={(e) => {
		if (e.target !== e.currentTarget || (e.key !== 'Enter' && e.key !== ' ')) return;
		e.preventDefault();
		onplay(e);
	}}
>
	{#if picked !== undefined}
		<span class="pointer-events-none flex justify-center"><Checkbox checked={picked} tabindex={-1} /></span>
	{:else}
		<span class="relative text-center tabular-nums {active ? 'text-primary' : ''}">
			<span class={active ? 'invisible' : 'group-hover:invisible'}>{many(index + 1)}</span>
			{#if active}
				<HugeiconsIcon
					icon={VolumeHighIcon}
					class="absolute inset-0 m-auto h-3.5 w-3.5 group-hover:invisible"
				/>
			{/if}
			<HugeiconsIcon
				icon={PlayIcon}
				altIcon={PauseIcon}
				showAlt={active && !playback.paused}
				class="invisible absolute inset-0 m-auto h-3.5 w-3.5 group-hover:visible"
			/>
		</span>
	{/if}
	<span class="relative h-10 w-10 overflow-hidden rounded-md bg-muted">
		{#if song.thumbnail}
			<img
				src={thumb(song.thumbnail, 96)}
				alt=""
				class="h-full w-full object-cover"
				onerror={coverMissed}
			/>
		{:else}
			<CoverFallback />
		{/if}
	</span>
	<span class="min-w-0" data-title-box>
		<span class="flex min-w-0 text-sm">
			<span
				class="min-w-0 flex-1 overflow-hidden whitespace-nowrap font-medium [overflow-wrap:anywhere] {active
					? 'text-primary'
					: 'text-foreground'}"
				{@attach fitRow(song.title)}
			>
				{song.title}
			</span>
			{#if row.kept !== null}
				<span
					class="ml-2 flex shrink-0 items-center text-primary {row.kept ? '' : 'opacity-40'}"
					title={row.kept ? t('own.kept') : t('downloads.waiting')}
				>
					<HugeiconsIcon icon={CheckmarkCircle02Icon} altIcon={CloudDownloadIcon} showAlt={!row.kept} class="h-3.5 w-3.5" />
				</span>
			{/if}
		</span>
		{#if !table.artist}
			<span class="flex min-w-0"><ArtistLine runs={song.artist_runs} text={song.artists} own={song.video_id} /></span>
		{/if}
	</span>
	{#if table.artist}
		<span class="flex min-w-0" title={song.artists}>
			<ArtistLine runs={song.artist_runs} text={song.artists} own={song.video_id} />
		</span>
	{/if}
	{#if table.album}
		<span class="flex min-w-0" title={song.album}>
			{#if song.album}
				<button
					class="cursor-pointer truncate text-left hover:text-foreground hover:underline"
					onclick={(e) => {
						e.stopPropagation();
						if (song.album_id) goto(`/album/${encodeURIComponent(song.album_id)}`);
						else openOwnAlbum(song.video_id);
					}}
				>
					{song.album}
				</button>
			{:else}
				<span class="truncate">{song.album ?? ''}</span>
			{/if}
		</span>
	{/if}
	{#if table.year}<span class="tabular-nums">{row.year || ''}</span>{/if}
	{#if table.genre}<span class="truncate" title={row.genre}>{row.genre}</span>{/if}
	{#if table.quality}
		<span>
			{#if row.quality}
				<span
					class="rounded-md px-1.5 py-0.5 text-[0.6875rem] font-semibold tabular-nums {row.hires
						? 'bg-primary/15 text-primary'
						: 'bg-muted'}"
				>
					{row.quality}
				</span>
			{/if}
		</span>
	{/if}
	<span class="text-right tabular-nums">{song.duration ?? ''}</span>
	<button
		class="cursor-pointer rounded-md p-1.5 {liked
			? 'text-primary'
			: 'on-hover hover:text-foreground group-hover:visible'}"
		aria-label={liked ? t('player.remove_from_liked') : t('player.save_to_liked')}
		aria-pressed={liked}
		onclick={(e) => {
			e.stopPropagation();
			toggleRating(song, 'like');
		}}
	>
		<HugeiconsIcon icon={FavouriteIcon} class="h-4 w-4 {liked ? 'fill-current' : ''}" />
	</button>
	<TrackMenu
		{song}
		onAdd={() => openAddToPlaylist(song)}
		triggerClass="on-hover group-hover:visible"
	/>
</div>
