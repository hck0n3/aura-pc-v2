<script lang="ts">
	// "Your year in Aura" (/wrapped/2026) and "Your month" (/wrapped/2026-12): the way into the story,
	// and under it the period's most played songs as a list to play or keep. Counted on this computer.
	import { page } from '$app/state';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Image01Icon, PlayIcon, Playlist02Icon, SparklesIcon } from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import { Skeleton } from '$lib/components/ui/skeleton';
	import ErrorState from '$lib/components/ErrorState.svelte';
	import SectionHeading from '$lib/components/SectionHeading.svelte';
	import TrackRow from '$lib/components/TrackRow.svelte';
	import WrappedStory from '$lib/components/WrappedStory.svelte';
	import * as api from '$lib/api';
	import { artistPage } from '$lib/browse';
	import { currentLocale, t } from '$lib/i18n.svelte';
	import { openAddToPlaylist, openNewPlaylist, openPlayer, playback, ui } from '$lib/player.svelte';
	import { tagOf } from '$lib/stats';
	import {
		MIN_MINUTES,
		MIN_PLAYS,
		cardsOf,
		parsePeriod,
		rangeBefore,
		rangeOf,
		yearNow,
		type Period
	} from '$lib/wrapped';
	import { periodName, periodTitle, viewOf } from '$lib/wrappedview';

	const period = $derived(parsePeriod(page.params.period ?? '') ?? yearNow());
	const tag = $derived(tagOf(currentLocale.id));
	let recap = $state.raw<api.Recap | null>(null);
	let error = $state<string | null>(null);
	let open = $state(false);

	async function load(p: Period) {
		recap = null;
		error = null;
		try {
			const r = await api.wrapped(...rangeOf(p), rangeBefore(p));
			if (p === period) recap = r;
		} catch (e) {
			if (p === period) error = String(e);
		}
	}
	$effect(() => {
		load(period);
	});

	// Photos of the artists the cards name; until one lands, the cover of their most-heard song.
	let photos = $state<Record<string, string>>({});
	$effect(() => {
		const named = [...(recap?.topArtists.slice(0, 5) ?? []), recap?.topNewArtist];
		for (const id of new Set(named.map((a) => a?.id))) {
			if (!id?.startsWith('UC')) continue;
			artistPage(id).then((p) => {
				const src = p?.avatar ?? p?.thumbnail;
				if (src) photos = { ...photos, [id]: src };
			});
		}
	});

	const cards = $derived(recap ? cardsOf(recap, period) : null);
	const views = $derived(
		recap && cards ? cards.map((c) => viewOf(c, recap!, period, tag, photos)) : []
	);
	const num = $derived(new Intl.NumberFormat(tag));
	const songs = $derived(
		recap?.topSongs.map((s) => ({ ...s.song, play_count: num.format(s.plays) })) ?? []
	);
	const name = $derived(periodName(period, tag));
	const listTitle = $derived(t('wrapped.list_title', { period: name }));

	function play(i: number | null) {
		openPlayer();
		api.playPlaylist(songs, i, undefined, listTitle, false);
	}
</script>

<div class="relative isolate p-6">
	<div
		class="page-wash pointer-events-none absolute right-0 top-0 -z-10 h-[28rem] opacity-20"
		style="background:radial-gradient(90% 75% at 90% 0%, var(--primary) 0%, transparent 70%)"
	></div>
	<header class="pb-10 pt-6">
		<h1 class="text-sm font-semibold text-primary">{periodTitle(period)}</h1>
		<p class="mt-2 font-heading text-6xl font-bold tracking-tight">{name}</p>
		{#if views.length}
			<p class="mt-3 text-muted-foreground">
				{t(period.month === undefined ? 'wrapped.hero_year' : 'wrapped.hero_month')}
			</p>
			<!-- A year has the Recap, told with its music; its cards stay one click away as pictures. -->
			<div class="mt-5 flex flex-wrap gap-2">
				<Button
					class="gap-2 rounded-full"
					onclick={() => (period.month === undefined ? (ui.recapOpen = period.year) : (open = true))}
				>
					<HugeiconsIcon icon={SparklesIcon} class="h-4 w-4" /> {t('wrapped.start')}
				</Button>
				{#if period.month === undefined}
					<Button variant="outline" class="gap-2 rounded-full" onclick={() => (open = true)}>
						<HugeiconsIcon icon={Image01Icon} class="h-4 w-4" /> {t('wrapped.cards')}
					</Button>
				{/if}
			</div>
		{/if}
	</header>

	{#if error}
		<ErrorState message={error} onRetry={() => load(period)} />
	{:else if !recap}
		<Skeleton class="h-56 w-full rounded-2xl" />
	{:else if !views.length}
		<h2 class="font-heading text-xl font-bold">{t('wrapped.too_little_title')}</h2>
		<p class="mt-2 max-w-prose text-sm text-muted-foreground">
			{t('wrapped.too_little', { plays: MIN_PLAYS, minutes: MIN_MINUTES })}
		</p>
	{:else}
		<section class="content-in">
			<SectionHeading title={listTitle} icon={Playlist02Icon} />
			<div class="mb-3 flex gap-2">
				<Button size="sm" class="gap-2 rounded-full" onclick={() => play(0)}>
					<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" /> {t('common.play_all')}
				</Button>
				<Button
					size="sm"
					variant="outline"
					class="gap-2 rounded-full"
					onclick={() => openNewPlaylist(songs)}
				>
					<HugeiconsIcon icon={Playlist02Icon} class="h-4 w-4" /> {t('wrapped.list_save')}
				</Button>
			</div>
			{#each songs as song, i (song.video_id)}
				<TrackRow
					{song}
					index={i}
					showPlayCount
					lazy
					active={song.video_id === playback.now?.videoId}
					onplay={() => play(i)}
					onAdd={() => openAddToPlaylist(song)}
				/>
			{/each}
		</section>
		<WrappedStory bind:open cards={views} {period} />
	{/if}
</div>
