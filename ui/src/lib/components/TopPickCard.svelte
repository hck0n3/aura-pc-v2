<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// One 3:4 card of "Destacados para ti". What is on it is a picture (a cover, some faces, a mood's
	// emblem) with up to three lines over its foot, so its colours are the card's own and stay put
	// in every theme; only the frame and the focus ring are the app's.
	import AuraLoader from './AuraLoader.svelte';
	import CoverFallback from './CoverFallback.svelte';
	import MoodArt from './MoodArt.svelte';
	import PlaylistCover from './PlaylistCover.svelte';
	import type { SongItem } from '$lib/api';
	import { groundOf } from '$lib/playlistcover';
	import { thumb } from '$lib/thumb';
	import { dropCover, seekCover, songPicture } from '$lib/songcover.svelte';
	import { PALETTES, type Mood, type Pick } from '$lib/toppicks';

	let {
		pick,
		song,
		covers = [],
		eyebrow,
		title,
		subtitle,
		busy = false,
		onplay
	}: {
		pick?: Pick;
		/** A song card, in place of `pick`. */
		song?: SongItem;
		/** Photos for a card of circles, biggest first. */
		covers?: string[];
		eyebrow?: string;
		title: string;
		subtitle?: string;
		busy?: boolean;
		onplay: () => void;
	} = $props();

	const MOOD: Record<Mood, [string, string, string]> = {
		energy: ['#1EBD38', '#E2F6A2', '#E8FF9C'],
		relax: ['#31AFF3', '#B4E9FF', '#D6F3FF'],
		feeling_blue: ['#253AB2', '#6CC4FF', '#A9DBFF'],
		feel_good: ['#F2A900', '#FFE8A0', '#FFF27A'],
		focus: ['#F28400', '#FFD6A4', '#FFE2B8'],
		heartbreak: ['#EA3520', '#FFA690', '#FFC9BC'],
		love: ['#F34CA0', '#FFB8DC', '#FFD0EA']
	};
	// Where each photo sits: its centre as shares of the card's width and height, and its diameter as
	// a share of the width.
	const SLOTS: Record<number, [number, number, number][]> = {
		1: [[0.5, 0.34, 0.66]],
		2: [
			[0.4, 0.28, 0.6],
			[0.72, 0.52, 0.36]
		],
		3: [
			[0.37, 0.257, 0.594],
			[0.76, 0.48, 0.333],
			[0.457, 0.608, 0.29]
		]
	};

	const palette = $derived(pick && 'palette' in pick ? PALETTES[pick.palette] : null);
	const mood = $derived(pick?.type === 'mood' ? MOOD[pick.mood] : null);
	const eyebrowColor = $derived(
		palette ? palette[2] : mood ? mood[2] : pick?.type === 'discovery' ? '#CDBDFF' : 'rgb(255 255 255 / .85)'
	);
	const cover = $derived(
		songPicture(song?.video_id, song?.thumbnail) ??
			(pick?.type === 'release' ? pick.item.thumbnail : undefined)
	);
	const photo = $derived(pick?.type === 'featured' ? pick.photo : undefined);
	let failed = $state<Record<string, boolean>>({});
	const shown = $derived(covers.filter((c) => !failed[c]).slice(0, 3));
	const fail = (url: string) => (failed[url] = true);
</script>

<button
	class="top-pick group/pick relative block aspect-[3/4] w-full cursor-pointer overflow-hidden rounded-xl bg-muted text-left text-white outline-none focus-visible:ring-2 focus-visible:ring-ring"
	style:background={palette
		? `linear-gradient(${palette[0]}, ${palette[1]})`
		: mood
			? mood[0]
			: pick?.type === 'discovery'
				? 'linear-gradient(#24104F, #4B1FA6)'
				: pick?.type === 'mix'
					? groundOf(pick.item.id)
					: undefined}
	onclick={onplay}
	disabled={busy}
	title={[eyebrow, title].filter(Boolean).join(' · ')}
>
	{#if palette}
		{#each shown as url, i (url)}
			{@const [x, y, d] = SLOTS[shown.length][i]}
			<img
				src={thumb(url, 360)}
				alt=""
				loading="lazy"
				draggable="false"
				onerror={() => fail(url)}
				class="absolute rounded-full object-cover object-[center_22%]"
				style="width:{d * 100}%;aspect-ratio:1;left:{(x - d / 2) * 100}%;top:{y * 100 - d * 37.5}%"
			/>
		{:else}
			<!-- None of its songs has a cover, or none loaded. -->
			<div class="absolute inset-x-[16%] top-[8%] aspect-square rounded-full"><CoverFallback /></div>
		{/each}
	{:else if mood && pick?.type === 'mood'}
		<div class="absolute inset-x-[16%] top-[8%] aspect-square">
			<MoodArt mood={pick.mood} stroke={mood[1]} />
		</div>
	{:else if pick?.type === 'discovery'}
		<svg viewBox="0 0 75 100" class="absolute inset-0 h-full w-full" aria-hidden="true">
			{#each [6, 13, 20, 27, 34, 42, 50, 59, 69] as r, i (r)}
				<circle
					cx="37.5"
					cy="34"
					{r}
					fill="none"
					stroke="#CDBDFF"
					stroke-width=".55"
					opacity={0.8 - i * 0.07}
				/>
			{/each}
			<circle cx="37.5" cy="34" r="2.6" fill="#fff" />
		</svg>
	{:else if pick?.type === 'mix'}
		<!-- A playlist: its own cover, carried down to the text by the same colour. -->
		<div class="absolute inset-x-0 top-0 aspect-square [mask-image:linear-gradient(#000_88%,transparent)]">
			<PlaylistCover item={pick.item} px={240} />
		</div>
		<div class="foot absolute inset-0"></div>
	{:else if photo && !failed[photo]}
		<img
			src={thumb(photo, 600)}
			alt=""
			loading="lazy"
			draggable="false"
			onerror={() => fail(photo)}
			class="absolute inset-0 h-full w-full object-cover object-[center_20%]"
		/>
		<div class="foot absolute inset-0"></div>
	{:else if cover && !failed[cover]}
		<!-- The square cover keeps its whole picture; its own blurred foot carries it down to the text. -->
		<img
			src={thumb(cover, 64)}
			alt=""
			loading="lazy"
			draggable="false"
			class="absolute inset-x-[-10%] bottom-[-10%] h-[62%] w-[120%] max-w-none object-cover object-bottom blur-xl"
		/>
		<img
			src={thumb(cover, 480)}
			alt=""
			loading="lazy"
			draggable="false"
			onload={() => seekCover(song)}
			onerror={() => dropCover(song?.video_id) || fail(cover)}
			class="sleeve absolute inset-x-0 top-0 aspect-square w-full object-cover"
		/>
		<div class="foot absolute inset-0"></div>
	{:else}
		<CoverFallback class="sleeve absolute inset-x-0 top-0 aspect-square h-auto!" />
		<div class="foot absolute inset-0"></div>
	{/if}

	{#if palette || mood}<div class="shade absolute inset-0"></div>{/if}

	<span class="absolute inset-x-0 bottom-0 block p-[7%]">
		{#if eyebrow}
			<span class="block truncate text-xs font-medium" style:color={eyebrowColor}>{eyebrow}</span>
		{/if}
		<span class="mt-0.5 block font-heading text-base font-bold leading-tight [overflow-wrap:anywhere]" {@attach fitName(title, 2)}>{title}</span>
		{#if subtitle}
			<span class="mt-0.5 line-clamp-2 text-xs text-white/85">{subtitle}</span>
		{/if}
	</span>
	<span
		class="pointer-events-none absolute inset-0 rounded-[inherit] shadow-[inset_0_0_0_1px_rgb(255_255_255/.15)] group-hover/pick:shadow-[inset_0_0_0_2px_rgb(255_255_255/.45)]"
	></span>
	{#if busy}
		<span class="absolute inset-0 grid place-items-center bg-black/45">
			<AuraLoader class="size-10 text-white" />
		</span>
	{/if}
</button>

<style>
	.sleeve {
		-webkit-mask-image: linear-gradient(#000 78%, transparent);
		mask-image: linear-gradient(#000 78%, transparent);
	}
	.shade {
		background: linear-gradient(transparent 50%, rgb(0 0 0 / 0.55));
	}
	.foot {
		background: linear-gradient(transparent 45%, rgb(0 0 0 / 0.45) 72%, rgb(0 0 0 / 0.82));
	}
</style>
