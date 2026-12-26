<script module lang="ts">
	// Module scope: back from a show, the search you opened it from is still there.
	let lastQuery = '';
</script>

<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		Cancel01Icon,
		FavouriteIcon,
		Globe02Icon,
		PlayIcon,
		PodcastIcon,
		Search01Icon
	} from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import { Input } from '$lib/components/ui/input';
	import { Skeleton } from '$lib/components/ui/skeleton';
	import ErrorState from './ErrorState.svelte';
	import MediaCardSkeleton from './MediaCardSkeleton.svelte';
	import PodcastCard from './PodcastCard.svelte';
	import PodcastCover from './PodcastCover.svelte';
	import PodcastRail from './PodcastRail.svelte';
	import PodcastRegionDialog from './PodcastRegionDialog.svelte';
	import SectionHeading from './SectionHeading.svelte';
	import * as api from '$lib/api';
	import type { PodcastProgress, PodcastShow } from '$lib/api';
	import { getCached, putCached } from '$lib/pagecache';
	import { toast } from '$lib/player.svelte';
	import { CATEGORIES, defaultRegion, minuteOf, regionName, unfinished } from '$lib/podcasts';
	import { podcasts } from '$lib/podcasts.svelte';
	import { currentLocale, t } from '$lib/i18n.svelte';

	const region = $derived(podcasts.region ?? defaultRegion(navigator.languages));
	const half = $derived(unfinished(podcasts.progress));

	// --- charts ---------------------------------------------------------------------------------
	type Chart = { shows: PodcastShow[] | null; error: string | null };
	let charts = $state<Record<number, Chart>>({});

	async function loadCharts(country: string) {
		await Promise.all(
			CATEGORIES.map(async ({ genre }) => {
				const key = `podcasts:${country}:${genre}`;
				const hit = getCached<PodcastShow[]>(key);
				charts[genre] = { shows: hit, error: null };
				if (hit) return;
				let next: Chart;
				try {
					const shows = await api.podcastTop(genre, country);
					putCached(key, shows);
					next = { shows, error: null };
				} catch (e) {
					next = { shows: null, error: String(e) };
				}
				if (country === region) charts[genre] = next; // else another country was picked meanwhile
			})
		);
	}
	// Once what is stored is known, or a saved country would first load the default one's charts.
	$effect(() => {
		if (podcasts.loaded) loadCharts(region);
	});
	const failed = $derived(CATEGORIES.every((c) => charts[c.genre]?.error));

	let picking = $state(false);
	function pickRegion(code: string) {
		podcasts.region = code;
		api.podcastSetRegion(code).catch((e) => toast.error(String(e)));
	}

	const jump = (genre: number) =>
		document.getElementById(`genre-${genre}`)?.scrollIntoView({ behavior: 'smooth' });

	// --- search ---------------------------------------------------------------------------------
	let query = $state(lastQuery);
	let searched = $state('');
	let results = $state<PodcastShow[] | null>(null);
	let searching = $state(false);
	let error = $state<string | null>(null);

	async function runSearch() {
		const q = query.trim();
		if (!q) return clearSearch();
		searched = lastQuery = q;
		error = null;
		const key = `podcasts:search:${q}`;
		results = getCached<PodcastShow[]>(key);
		if (results) return;
		searching = true;
		try {
			const found = await api.podcastSearch(q);
			putCached(key, found);
			if (searched === q) results = found;
		} catch (e) {
			if (searched === q) error = String(e);
		} finally {
			if (searched === q) searching = false;
		}
	}
	function clearSearch() {
		query = searched = lastQuery = '';
		results = null;
		error = null;
		searching = false;
	}
	onMount(() => {
		if (query) runSearch();
	});

	// --- continue listening ---------------------------------------------------------------------
	const resume = (p: PodcastProgress) =>
		api.podcastResume(p.audioUrl).catch((e) => toast.error(String(e)));
	const heard = (p: PodcastProgress) =>
		p.durationMs > 0 ? Math.min(100, (p.positionMs / p.durationMs) * 100) : 0;
</script>

<div class="relative isolate">
	<div
		class="page-wash pointer-events-none absolute right-0 top-0 -z-10 h-72 overflow-hidden"
		aria-hidden="true"
	>
		<div
			class="absolute inset-0 opacity-[0.18]"
			style="background:radial-gradient(90% 75% at 10% 0%, var(--primary) 0%, transparent 70%)"
		></div>
		<div class="absolute inset-0 bg-gradient-to-b from-transparent to-background"></div>
	</div>

	<h1 class="px-6 pt-10 font-heading text-4xl font-bold tracking-tight">{t('podcasts.title')}</h1>

	<div class="px-6 pt-4">
		<form
			class="relative max-w-2xl"
			onsubmit={(e) => {
				e.preventDefault();
				runSearch();
			}}
		>
			<HugeiconsIcon
				icon={Search01Icon}
				class="pointer-events-none absolute left-4 top-1/2 z-10 h-5 w-5 -translate-y-1/2 text-muted-foreground"
			/>
			<Input
				bind:value={query}
				placeholder={t('podcasts.search_placeholder')}
				aria-label={t('podcasts.search_placeholder')}
				class="h-12 rounded-full bg-card/80 pl-12 text-base shadow-sm md:text-base"
				oninput={() => {
					// Emptying the field by hand is the same as the X.
					if (!query) clearSearch();
				}}
			/>
			{#if query}
				<button
					type="button"
					class="absolute right-2 top-1/2 z-10 flex h-8 w-8 -translate-y-1/2 cursor-pointer items-center justify-center rounded-full text-muted-foreground transition-colors hover:bg-foreground/10 hover:text-foreground"
					aria-label={t('podcasts.clear_search')}
					title={t('podcasts.clear_search')}
					onclick={clearSearch}
				>
					<HugeiconsIcon icon={Cancel01Icon} class="h-4 w-4" />
				</button>
			{/if}
		</form>
	</div>

	<div class="px-6 pb-10 pt-8">
		{#if error}
			<ErrorState message={error} onRetry={runSearch} />
		{:else if searching}
			<div class="card-grid" aria-hidden="true">
				{#each Array(12) as _, i (i)}<MediaCardSkeleton />{/each}
			</div>
		{:else if results}
			{#if results.length}
				<div class="card-grid content-in">
					{#each results as show (show.feedUrl)}<PodcastCard {show} />{/each}
				</div>
			{:else}
				<p class="text-sm text-muted-foreground">{t('common.no_results', { query: searched })}</p>
			{/if}
		{:else}
			<div class="content-in flex flex-col gap-12">
				{#if half.length}
					<section>
						<SectionHeading title={t('podcasts.continue')} icon={PlayIcon} />
						<div class="grid gap-x-6 gap-y-1 md:grid-cols-2 xl:grid-cols-3">
							{#each half as p (p.audioUrl)}
								<button
									class="flex min-w-0 cursor-pointer items-center gap-3 rounded-lg p-1.5 text-left transition-colors hover:bg-accent/10"
									onclick={() => resume(p)}
								>
									<PodcastCover url={p.artworkUrl} class="w-14 rounded-md" />
									<span class="min-w-0 flex-1">
										<span class="block text-sm font-medium [overflow-wrap:anywhere]" {@attach fitName(p.title)}>{p.title}</span>
										<span class="block truncate text-xs text-muted-foreground">
											▶ {t('podcasts.at_minute', { n: minuteOf(p.positionMs) })} · {p.showTitle}
										</span>
										<span class="mt-1.5 block h-1 overflow-hidden rounded-full bg-foreground/10">
											<span class="block h-full bg-primary" style="width:{heard(p)}%"></span>
										</span>
									</span>
								</button>
							{/each}
						</div>
					</section>
				{/if}
				{#if podcasts.pinned.length}
					<PodcastRail title={t('podcasts.yours')} icon={FavouriteIcon} shows={podcasts.pinned} />
				{/if}

				<div class="flex flex-col gap-4">
					<SectionHeading
						title={t('podcasts.top_in', { region: regionName(region, currentLocale.id) })}
						icon={PodcastIcon}
					>
						<Button variant="outline" size="sm" class="gap-2" onclick={() => (picking = true)}>
							<HugeiconsIcon icon={Globe02Icon} class="h-4 w-4" />
							{t('podcasts.region')}
						</Button>
					</SectionHeading>
					<div class="flex flex-wrap gap-2" role="group" aria-label={t('podcasts.categories')}>
						{#each CATEGORIES as c (c.genre)}
							<button
								class="cursor-pointer rounded-full bg-foreground/5 px-3.5 py-1.5 text-sm font-medium text-foreground/75 transition-colors hover:bg-foreground/10 hover:text-foreground"
								onclick={() => jump(c.genre)}
							>
								{t(`podcasts.cat.${c.key}`)}
							</button>
						{/each}
					</div>
				</div>

				{#if failed}
					<ErrorState
						message={charts[CATEGORIES[0].genre].error!}
						onRetry={() => loadCharts(region)}
					/>
				{:else}
					{#each CATEGORIES as c (c.genre)}
						{@const chart = charts[c.genre]}
						<!-- A category that failed on its own, or has no chart in this country, is left out. -->
						{#if !chart?.error && (!chart?.shows || chart.shows.length)}
							<div id="genre-{c.genre}" class="scroll-mt-6">
								{#if chart?.shows}
									<PodcastRail title={t(`podcasts.cat.${c.key}`)} shows={chart.shows} />
								{:else}
									<Skeleton class="mb-4 h-6 w-44 rounded" />
									<div class="flex gap-2 overflow-hidden pb-2" aria-hidden="true">
										{#each Array(6) as _, i (i)}
											<div class="w-40 shrink-0"><MediaCardSkeleton /></div>
										{/each}
									</div>
								{/if}
							</div>
						{/if}
					{/each}
				{/if}
			</div>
		{/if}
	</div>
</div>

<PodcastRegionDialog bind:open={picking} {region} onpick={pickRegion} />
