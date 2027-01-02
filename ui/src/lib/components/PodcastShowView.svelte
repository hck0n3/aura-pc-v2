<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// One show: its cover and heart, and every episode by season with how far it was heard.
	import { onMount, tick } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { FavouriteIcon, PlayIcon } from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import ErrorState from './ErrorState.svelte';
	import PodcastCover from './PodcastCover.svelte';
	import TrackRowSkeleton from './TrackRowSkeleton.svelte';
	import * as api from '$lib/api';
	import type { PodcastEpisode, PodcastShow } from '$lib/api';
	import { getCached, putCached } from '$lib/pagecache';
	import { playback, toast } from '$lib/player.svelte';
	import { bySeason, minuteOf } from '$lib/podcasts';
	import { isPinned, podcasts, togglePin } from '$lib/podcasts.svelte';
	import { t } from '$lib/i18n.svelte';

	let { feed }: { feed: string } = $props();

	type Page = { show: PodcastShow; episodes: PodcastEpisode[] };
	const key = $derived(`podcast:${feed}`);
	let loaded = $state<Page | null>(null);
	let error = $state<string | null>(null);

	// The address only names the feed. A saved or started show has its name and cover here already,
	// so its header doesn't wait for the feed.
	const known = $derived.by((): PodcastShow => {
		const pinned = podcasts.pinned.find((s) => s.feedUrl === feed);
		if (pinned) return pinned;
		const p = podcasts.progress.find((p) => p.feedUrl === feed);
		return { id: feed, title: p?.showTitle ?? '', author: '', artworkUrl: '', feedUrl: feed };
	});
	const show = $derived(loaded?.show ?? known);
	const saved = $derived(isPinned(feed));

	async function load() {
		error = null;
		loaded = getCached<Page>(key);
		if (loaded) return;
		try {
			const page = await api.podcastEpisodes(known);
			putCached(key, page);
			loaded = page;
		} catch (e) {
			error = String(e);
		}
	}
	onMount(load);

	const groups = $derived(bySeason(loaded?.episodes ?? []));
	const seasons = $derived(groups.flatMap((g) => (g.season === null ? [] : [g.season])));
	const heard = $derived(new Map(podcasts.progress.map((p) => [p.audioUrl, p])));

	// A daily show brings thousands of episodes: rows mount as the page gets near them, or all at
	// once when a season further down is asked for.
	const CHUNK = 150;
	let limit = $state(CHUNK);
	const drawn = $derived.by(() => {
		let left = limit;
		return groups.flatMap((g) => {
			if (left <= 0) return [];
			const episodes = g.episodes.slice(0, left);
			left -= episodes.length;
			return [{ season: g.season, episodes }];
		});
	});
	function sentinel(node: HTMLElement) {
		const io = new IntersectionObserver(([e]) => e.isIntersecting && (limit += CHUNK), {
			rootMargin: '600px 0px'
		});
		io.observe(node);
		return () => io.disconnect();
	}
	async function jump(season: number) {
		limit = Infinity;
		await tick();
		document.getElementById(`season-${season}`)?.scrollIntoView();
	}

	async function play(index: number) {
		if (!loaded) return;
		try {
			await api.podcastPlay(loaded.show, loaded.episodes, index);
		} catch (e) {
			toast.error(String(e));
		}
	}

	function details(e: PodcastEpisode): string {
		const parts: string[] = [];
		if (e.episode) parts.push(t('podcasts.episode', { n: e.episode }));
		if (e.durationSec) {
			parts.push(t('podcasts.minutes', { n: Math.max(1, Math.floor(e.durationSec / 60)) }));
		}
		return parts.join(' · ');
	}
</script>

<div class="px-6 pb-10 pt-10">
	<header class="flex items-end gap-6">
		<PodcastCover url={show.artworkUrl} class="w-44 rounded-xl" />
		<div class="min-w-0 flex-1">
			<h1 class="font-heading text-3xl font-bold tracking-tight [overflow-wrap:anywhere]" {@attach fitName(show.title, 3)}>{show.title}</h1>
			<p class="mt-1 truncate text-sm text-muted-foreground">{show.author}</p>
			<div class="mt-4 flex gap-2">
				<Button class="gap-2" disabled={!loaded?.episodes.length} onclick={() => play(0)}>
					<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" />
					{t('podcasts.play_all')}
				</Button>
				<!-- Not before it has a name: it would be saved without one. -->
				<Button
					variant="outline"
					class="gap-2"
					disabled={!show.title}
					aria-pressed={saved}
					onclick={() => togglePin(show)}
				>
					<HugeiconsIcon
						icon={FavouriteIcon}
						class="h-4 w-4 {saved ? 'fill-current text-primary' : ''}"
					/>
					{t(saved ? 'podcasts.saved' : 'podcasts.save')}
				</Button>
			</div>
		</div>
	</header>

	<div class="mt-8">
		{#if error}
			<p class="text-sm font-medium">{t('podcasts.episodes_failed')}</p>
			<ErrorState message={error} onRetry={load} />
		{:else if !loaded}
			<div aria-hidden="true">
				{#each Array(8) as _, i (i)}<TrackRowSkeleton />{/each}
			</div>
		{:else if !loaded.episodes.length}
			<p class="text-sm text-muted-foreground">{t('podcasts.no_episodes')}</p>
		{:else}
			{#if seasons.length >= 2}
				<div class="rail mb-6 flex gap-2 overflow-x-auto">
					{#each seasons as s (s)}
						<button
							class="shrink-0 cursor-pointer rounded-full bg-foreground/5 px-3.5 py-1.5 text-sm font-medium text-foreground/75 transition-colors hover:bg-foreground/10 hover:text-foreground"
							onclick={() => jump(s)}
						>
							{t('podcasts.season', { n: s })}
						</button>
					{/each}
				</div>
			{/if}
			{#each drawn as g (g.season)}
				<section class="mb-8">
					{#if g.season !== null}
						<h2
							id="season-{g.season}"
							class="mb-2 scroll-mt-6 font-heading text-xl font-bold tracking-tight"
						>
							{t('podcasts.season', { n: g.season })}
						</h2>
					{/if}
					{#each g.episodes as { episode, index } (index)}
						{@const p = heard.get(episode.id)}
						{@const active = playback.now?.videoId === episode.id}
						<button
							class="flex w-full cursor-pointer items-center gap-3 rounded-lg p-2 text-left transition-colors hover:bg-accent/10 {active
								? 'bg-primary/10'
								: ''}"
							aria-current={active}
							onclick={() => play(index)}
						>
							<PodcastCover url={episode.artworkUrl || show.artworkUrl} class="w-11 rounded-md" />
							<span class="min-w-0 flex-1">
								<span
									class="block text-sm font-medium [overflow-wrap:anywhere] {active ? 'text-primary' : ''}"
									{@attach fitName(episode.title)}
								>
									{episode.title}
								</span>
								<span class="block truncate text-xs text-muted-foreground">{details(episode)}</span>
							</span>
							{#if p?.finished}
								<span class="shrink-0 text-xs text-muted-foreground">
									✓ {t('podcasts.finished')}
								</span>
							{:else if p && p.positionMs > 0}
								<span class="shrink-0 text-xs font-medium text-primary">
									▶ {t('podcasts.resume_at', { n: minuteOf(p.positionMs) })}
								</span>
							{/if}
						</button>
					{/each}
				</section>
			{/each}
			{#if limit < loaded.episodes.length}
				<!-- Remounted per chunk: the observer only fires on entering view. -->
				{#key limit}<div {@attach sentinel}></div>{/key}
			{/if}
		{/if}
	</div>
</div>
