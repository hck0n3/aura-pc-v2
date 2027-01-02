<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { PlayIcon } from '@hugeicons/core-free-icons';
	import CoverFallback from './CoverFallback.svelte';
	import AuraLoader from './AuraLoader.svelte';
	import type { BrowseItem, OwnAsk } from '$lib/api';
	import { thumb } from '$lib/thumb';
	import { dropCover, seekCover, songPicture } from '$lib/songcover.svelte';
	import { setDragItem } from '$lib/dnd';
	import { asSong, openItem, opens, playItem } from '$lib/browse';
	import ItemMenu from './ItemMenu.svelte';
	import FollowMark from './FollowMark.svelte';
	import ExplicitIcon from './ExplicitIcon.svelte';
	import LiveBadge from './LiveBadge.svelte';
	import SourceLine from './SourceLine.svelte';
	import PlaylistCover from './PlaylistCover.svelte';
	import { playlistLine } from '$lib/playlistline';
	import { t } from '$lib/i18n.svelte';

	let {
		item,
		compact = false,
		own,
		cloud = false,
		onplay
	}: {
		item: BrowseItem;
		compact?: boolean;
		/** Its songs, where they are the user's own files: what the menu works with. */
		own?: OwnAsk;
		/** Says on its cover that it is in the user's cloud, among what is not. */
		cloud?: boolean;
		/** What playing it is, for a song out of a list. */
		onplay?: () => void;
	} = $props();

	const round = $derived(item.kind === 'artist');
	const picture = $derived(item.kind === 'song' ? songPicture(item.id, item.thumbnail) : item.thumbnail);
	const subtitle = $derived(item.kind === 'playlist' ? playlistLine(item) : item.subtitle);

	// Google's CDN doesn't serve every rewritten size — asking for one it doesn't have 404s, and the
	// browser then paints its broken-image glyph. So: try the sized URL, retry the original once, and
	// only then fall back to a neutral icon tile.
	let attempt = $state(0);
	$effect(() => {
		picture; // re-arm when the card is reused for a different item
		attempt = 0;
	});
	const sized = $derived(thumb(picture, 400));
	// The cover slot is 144px (`.card-grid` is 10rem columns), so 400px is roughly seven times the
	// pixels a 1x display can show, and WebKit holds the decoded bitmap at the size it was given.
	// srcset hands the choice to the engine instead of guessing: 200 where that is all the screen
	// has, 400 where the pixels are real. Both sizes verified live against yt3 covers, and the
	// retry chain below still catches a size the CDN turns out not to serve.
	const small = $derived(thumb(picture, 200));
	// Undefined when `thumb` left the URL alone (not a Google CDN URL, or a local file), where two
	// candidates would be the same image twice, and on the retry, which is deliberately unsized.
	const srcset = $derived(
		attempt === 0 && small && sized && small !== sized ? `${small} 1x, ${sized} 2x` : undefined
	);
	const src = $derived(attempt === 0 ? sized : picture);
	// Skip the retry when `thumb` left the URL untouched — it would refetch the same dead URL.
	const imgFailed = () => {
		if (attempt === 0 && sized !== picture) attempt = 1;
		else if (!dropCover(item.id)) attempt = 2;
	};

	let playing = $state(false); // in-flight guard for the fetch-then-play path

	async function playNow() {
		if (onplay) return onplay();
		if (playing) return;
		playing = true;
		try {
			await playItem(item);
		} finally {
			playing = false;
		}
	}
</script>

<!-- data-ctx: right-clicking anywhere on the card opens the ⋯ menu below at the pointer. -->
<div class="group relative flex w-full flex-col gap-2" data-ctx>
	<!-- draggable: every card is a drag source for home's Shortcuts grid (the only drop target). -->
	<div
		class="flex flex-col text-left hover:bg-accent/10 {compact
			? 'gap-1.5 rounded-lg p-1.5'
			: 'gap-2 rounded-xl p-2'}"
		role="button"
		tabindex="0"
		draggable="true"
		ondragstart={(e) => setDragItem(e, item)}
		data-open={opens(item)}
		onclick={() => (onplay ? onplay() : openItem(item))}
		onkeydown={(e) => {
			if (e.target !== e.currentTarget) return;
			if (e.key === 'Enter' || e.key === ' ') {
				e.preventDefault();
				if (onplay) onplay();
				else openItem(item);
			}
		}}
		title={item.subtitle ? `${item.title} — ${item.subtitle}` : item.title}
	>
		<!-- What hover shows (this shadow, the play button, the menu button) is switched by
		     `visibility`, with no fade: see "Hover controls" in docs/UI-PERFORMANCE.md. A wrapper,
		     because the shadow has to paint outside a box that the cover below clips. -->
		<div class="relative">
			<div
				class="pointer-events-none absolute inset-0 on-hover shadow-xl group-hover:visible {round
					? 'rounded-full'
					: 'rounded-lg'}"
			></div>
			<!-- No resting shadow. Measured (perf/hover.mjs, 300 cards, scrolled): it was three quarters
			     of the hover cost, and not because of the hovered card. WebKit rasterizes in tiles, so
			     repainting one card re-rasterizes its whole tile, and that means re-blurring the shadow
			     of every card in the tile. One blurred shadow per cover, nine covers a tile, on every
			     card the pointer crosses. Dropping it took p90 frame time from ~105ms to ~33ms; the
			     hover lift below is nearly free by comparison because only one card ever has it. -->
			<div
				class="relative aspect-square w-full overflow-hidden bg-muted {round
					? 'rounded-full'
					: 'rounded-lg'}"
			>
				{#if item.kind === 'playlist'}
					<PlaylistCover {item} px={compact ? 120 : 200} />
				{:else}
					<!-- Aura's picture sits under the cover: it shows while the cover loads, and stays when
					     there is none. ponytail: a cover with transparency shows it through. -->
					<CoverFallback late={!!picture && attempt < 2} class="absolute inset-0" />
					{#if picture && attempt < 2}
						<!-- No hover zoom (#341). On Chromium (WebView2) a transform transition is a
						     composited animation, and each one starting or ending re-layerizes the whole
						     page, so sweeping the pointer across a shelf did it on every card. Home top,
						     perf/scroll.mjs at 4x CPU, hovering: 46-52% of frames over 20 ms in 1.0.0, 7-9%
						     without this, StackCard's lift and the art-wash promotion. -->
						<img
							{src}
							{srcset}
							alt=""
							class="relative h-full w-full object-cover"
							loading="lazy"
							draggable="false"
							onload={() => item.kind === 'song' && seekCover(asSong(item))}
							onerror={imgFailed}
						/>
					{/if}
				{/if}
				{#if item.live}
					<div class="absolute left-2 top-2"><LiveBadge onArt /></div>
				{/if}
				{#if cloud}
					<!-- The menu button takes its corner under the pointer. -->
					<div
						class="absolute right-1.5 top-1.5 rounded-full bg-black/85 px-2 py-1 text-[0.6875rem] leading-none group-hover:invisible"
					>
						<SourceLine source="cloud" />
					</div>
				{/if}
				{#if item.kind !== 'artist'}
					<button
						data-card-play
						class="absolute flex cursor-pointer items-center justify-center rounded-full bg-primary text-primary-foreground on-hover shadow-lg group-hover:visible {compact
							? 'bottom-1.5 right-1.5 h-7 w-7'
							: 'bottom-2 right-2 h-9 w-9'} {playing ? 'shown!' : ''}"
						disabled={playing}
						aria-label={t('player.play')}
						onclick={(e) => {
							e.stopPropagation();
							playNow();
						}}
					>
						{#if playing}
							<AuraLoader class="{compact ? 'size-5' : 'size-6'} text-primary-foreground" />
						{:else}
							<HugeiconsIcon icon={PlayIcon} class={compact ? 'h-3 w-3' : 'h-4 w-4'} />
						{/if}
					</button>
				{/if}
			</div>
		</div>
		<div class="min-w-0 {round ? 'text-center' : ''}">
			<div class="font-medium {compact ? 'text-xs' : 'text-sm'} [overflow-wrap:anywhere]" {@attach fitName(item.title)}>{item.title}</div>
			{#if subtitle || item.explicit}
				<div
					class="flex items-center gap-1 text-muted-foreground {round
						? 'justify-center'
						: ''} {compact ? 'text-[0.6875rem]' : 'text-xs'}"
				>
					{#if item.explicit}
						<ExplicitIcon class="h-3 w-3 shrink-0" />
					{/if}
					<span class="truncate">{subtitle}</span>
				</div>
			{/if}
			{#if own && round}
				<FollowMark name={item.title} class="justify-center {compact ? 'text-[0.6875rem]' : 'text-xs'}" />
			{/if}
		</div>
	</div>
	<!-- bg-background/90, not /80 with a backdrop-blur: a backdrop-filter makes WebKit snapshot and
	     blur everything under the button, on every card in the grid, whether or not the card is
	     hovered. At 90% over artwork there is nothing left to blur that you can see. -->
	<ItemMenu
		{item}
		{own}
		triggerClass="absolute right-3 top-3 flex h-8 w-8 items-center justify-center rounded-full bg-background/90 text-foreground on-hover shadow-md hover:bg-background group-hover:visible cursor-pointer"
	/>
</div>
