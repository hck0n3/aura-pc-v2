<script lang="ts">
	// "Destacados para ti", as on Aura Android: the day's cards, then one per song of Quick picks.
	// The cards are drawn in `foryou.svelte.ts`; this lays them out and gives them their words.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { ArrowLeft01Icon, ArrowRight01Icon, PlayIcon } from '@hugeicons/core-free-icons';
	import SectionHeading from './SectionHeading.svelte';
	import TopPickCard from './TopPickCard.svelte';
	import TrackMenu from './TrackMenu.svelte';
	import { forYou, pickId, playPick, playQuickPicks } from '$lib/foryou.svelte';
	import { openAddToPlaylist, playSong } from '$lib/player.svelte';
	import type { Pick } from '$lib/toppicks';
	import { t } from '$lib/i18n.svelte';

	/** The station needs songs to play; every other card fetches its own. */
	const picks = $derived(forYou.picks.filter((p) => p.type !== 'station' || forYou.quick.length));
	const stationCovers = $derived(
		[...new Set(forYou.quick.flatMap((s) => (s.thumbnail ? [s.thumbnail] : [])))].slice(0, 3)
	);

	function words(p: Pick): { eyebrow?: string; title: string; subtitle?: string } {
		switch (p.type) {
			case 'release':
				return {
					eyebrow: t('home.picks.new_from', { name: p.artist.name }),
					title: p.item.title,
					subtitle: p.year
				};
			case 'station':
				return { eyebrow: t('home.picks.made_for_you'), title: t('home.kinds.quick_picks') };
			case 'mood':
				return {
					eyebrow: t('home.picks.mood_for_you'),
					title: t(`home.moods.${p.mood}`),
					subtitle: t(`home.moods.${p.mood}_line`)
				};
			case 'similar':
				return {
					eyebrow: t('home.picks.featuring', { name: p.artist.name }),
					title: t('home.picks.and_similar', { name: p.artist.name })
				};
			case 'featured':
				return {
					eyebrow: t('home.picks.featuring', { name: p.artist.name }),
					title: p.artist.name,
					subtitle: p.audience
				};
			case 'mix':
				return { eyebrow: t('home.picks.made_for_you'), title: p.item.title };
			case 'discovery':
				return { eyebrow: t('home.picks.made_for_you'), title: t('home.picks.discovery') };
		}
	}

	let row = $state<HTMLDivElement | null>(null);
	let canLeft = $state(false);
	let canRight = $state(true);
	function update() {
		if (!row) return;
		canLeft = row.scrollLeft > 4;
		canRight = row.scrollLeft + row.clientWidth < row.scrollWidth - 4;
	}
	// A ResizeObserver reports after layout, so its reads are free (see Shelf's `measured`).
	const measured = (el: HTMLElement) => {
		const ro = new ResizeObserver(update);
		ro.observe(el);
		return () => ro.disconnect();
	};
	const page = (dir: 1 | -1) =>
		row?.scrollBy({ left: dir * Math.round(row.clientWidth * 0.85), behavior: 'smooth' });
</script>

{#if picks.length || forYou.quick.length}
	<section>
		<SectionHeading title={t('home.top_picks')}>
			{#if forYou.quick.length}
				<button
					onclick={playQuickPicks}
					class="flex shrink-0 cursor-pointer items-center gap-1.5 rounded-full px-2.5 py-1 text-sm font-semibold text-primary transition-colors hover:bg-primary/10"
				>
					<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" />
					{t('common.play_all')}
				</button>
			{/if}
			<button
				onclick={() => page(-1)}
				disabled={!canLeft}
				aria-label={t('a11y.scroll_left')}
				class="grid h-8 w-8 shrink-0 cursor-pointer place-items-center rounded-full bg-foreground/10 transition-colors hover:bg-foreground/20 disabled:cursor-default disabled:opacity-40"
			>
				<HugeiconsIcon icon={ArrowLeft01Icon} class="h-4 w-4" />
			</button>
			<button
				onclick={() => page(1)}
				disabled={!canRight}
				aria-label={t('a11y.scroll_right')}
				class="grid h-8 w-8 shrink-0 cursor-pointer place-items-center rounded-full bg-foreground/10 transition-colors hover:bg-foreground/20 disabled:cursor-default disabled:opacity-40"
			>
				<HugeiconsIcon icon={ArrowRight01Icon} class="h-4 w-4" />
			</button>
		</SectionHeading>
		<!-- -mr-6: the row runs to the window's edge, past the page's own margin, so a card cut there
		     reads as "there is more". No snapping or scroll anchoring: the day's cards arrive after the
		     songs do, and either would keep the songs in view and leave the cards off to the left. -->
		<div
			class="rail -mr-6 flex [overflow-anchor:none] gap-3.5 overflow-x-auto pb-2 pr-6"
			bind:this={row}
			onscroll={update}
			{@attach measured}
		>
			{#each picks as p (pickId(p))}
				{@const w = words(p)}
				<div class="w-[12.75rem] shrink-0">
					<TopPickCard
						pick={p}
						covers={p.type === 'station' ? stationCovers : p.type === 'similar' ? p.covers : []}
						eyebrow={w.eyebrow}
						title={w.title}
						subtitle={w.subtitle}
						busy={forYou.starting === pickId(p)}
						onplay={() => playPick(p, w.title)}
					/>
				</div>
			{/each}
			{#each forYou.quick as song (song.video_id)}
				<div class="group relative w-[12.75rem] shrink-0 [contain-intrinsic-size:auto_17rem] [content-visibility:auto]" data-ctx>
					<TopPickCard
						{song}
						title={song.title}
						subtitle={song.artists}
						onplay={() => playSong(song)}
					/>
					<div
						class="absolute right-2 top-2 opacity-0 transition-opacity focus-within:shown group-hover:shown"
					>
						<TrackMenu
							{song}
							onAdd={() => openAddToPlaylist(song)}
							triggerClass="flex h-8 w-8 cursor-pointer items-center justify-center rounded-full bg-black/50 text-white/80 transition hover:bg-black/70 hover:text-white"
						/>
					</div>
				</div>
			{/each}
		</div>
	</section>
{/if}
