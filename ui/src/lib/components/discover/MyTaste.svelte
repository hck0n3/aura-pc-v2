<script lang="ts">
	import { onMount } from 'svelte';
	import { HugeiconsIcon, type IconSvgElement } from '@hugeicons/svelte';
	import {
		ArrowDown01Icon,
		Clock01Icon,
		Delete02Icon,
		MusicNote03Icon,
		PinIcon,
		UserLove01Icon
	} from '@hugeicons/core-free-icons';
	import LikedGenres from './LikedGenres.svelte';
	import TasteSummary from './TasteSummary.svelte';
	import ErrorState from '$lib/components/ErrorState.svelte';
	import SectionHeading from '$lib/components/SectionHeading.svelte';
	import TrackRowSkeleton from '$lib/components/TrackRowSkeleton.svelte';
	import * as api from '$lib/api';
	import type { LearnedArtist, TasteCorrection } from '$lib/api';
	import { hiddenArtist } from '$lib/hidden.svelte';
	import { toast } from '$lib/player.svelte';
	import { t } from '$lib/i18n.svelte';

	let read = $state.raw<api.MyTaste | null>(null);
	const allowed = (a: { id?: string | null; name: string }) => !hiddenArtist(a.id, a.name);
	const taste = $derived(
		read && {
			...read,
			artists: read.artists.filter(allowed),
			summary: read.summary && {
				...read.summary,
				artists: read.summary.artists.filter(allowed),
				newArtist: read.summary.newArtist && allowed(read.summary.newArtist) ? read.summary.newArtist : null
			}
		}
	);
	let error = $state<string | null>(null);
	let busy = $state(false);

	async function load() {
		error = null;
		try {
			read = await api.myTaste();
		} catch (e) {
			error = String(e);
		}
	}
	onMount(() => void load());

	async function correct(artist: LearnedArtist, correction: TasteCorrection) {
		if (busy) return;
		busy = true;
		try {
			const now = await api.correctTaste(artist, correction);
			if (now) read = now;
			else toast(t('discover.taste.pins_full', { count: taste?.maxPins ?? 0 }));
		} catch (e) {
			toast.error(String(e));
		} finally {
			busy = false;
		}
	}
	const empty = $derived(
		!!taste && !taste.artists.length && !taste.styles.length && !taste.day.length
	);
</script>

{#snippet action(icon: IconSvgElement, label: string, on: boolean, run: () => void)}
	<button
		class="flex h-9 w-9 shrink-0 cursor-pointer items-center justify-center rounded-full transition hover:bg-muted hover:text-foreground disabled:opacity-50 {on
			? 'bg-primary/15 text-primary'
			: 'text-muted-foreground'}"
		aria-label={label}
		title={label}
		disabled={busy}
		onclick={run}
	>
		<HugeiconsIcon {icon} class="h-4 w-4" />
	</button>
{/snippet}

{#snippet bar(name: string, percent: number)}
	<div class="mb-3">
		<div class="mb-1 flex justify-between gap-3 text-sm">
			<span class="min-w-0 [overflow-wrap:anywhere]">{name}</span>
			<span class="text-muted-foreground tabular-nums">{percent}%</span>
		</div>
		<div class="h-1.5 overflow-hidden rounded-full bg-muted">
			<div class="h-full rounded-full bg-primary" style="width:{percent}%"></div>
		</div>
	</div>
{/snippet}

{#if error}
	<ErrorState message={error} onRetry={load} />
{:else if !taste}
	{#each Array(8) as _, i (i)}<TrackRowSkeleton />{/each}
{:else if empty}
	<p class="mb-8 text-sm text-muted-foreground">{t('discover.taste.empty')}</p>
	<LikedGenres onchange={load} />
{:else}
	{#if taste.summary}<TasteSummary summary={taste.summary} />{/if}
	<p class="mb-6 max-w-2xl text-sm text-muted-foreground">{t('discover.taste.intro')}</p>
	<div class="content-in grid gap-8 lg:grid-cols-[3fr_2fr]">
		{#if taste.artists.length}
			<section class="min-w-0">
				<SectionHeading title={t('discover.taste.artists')} icon={UserLove01Icon} />
				{#each taste.artists as artist (artist.id ?? artist.name)}
					<div class="flex items-center gap-1 rounded-xl px-2 py-1 transition hover:bg-accent/10">
						{#if artist.id}
							<a
								href="/artist/{encodeURIComponent(artist.id)}"
								class="min-w-0 text-sm font-medium [overflow-wrap:anywhere] hover:underline">{artist.name}</a
							>
						{:else}
							<span class="min-w-0 text-sm font-medium [overflow-wrap:anywhere]">{artist.name}</span>
						{/if}
						{#if artist.pinned || artist.less}
							<span
								class="ml-2 shrink-0 rounded-full px-2 py-0.5 text-[10px] font-medium uppercase tracking-wide {artist.pinned
									? 'bg-primary/15 text-primary'
									: 'bg-muted text-muted-foreground'}"
							>
								{artist.pinned ? t('discover.taste.pinned') : t('discover.taste.less')}
							</span>
						{/if}
						<span class="flex-1"></span>
						{@render action(
							PinIcon,
							artist.pinned ? t('discover.taste.unpin') : t('discover.taste.pin'),
							artist.pinned,
							() => correct(artist, artist.pinned ? 'unpin' : 'pin')
						)}
						{@render action(
							ArrowDown01Icon,
							artist.less ? t('discover.taste.undo_less') : t('discover.taste.play_less'),
							artist.less,
							() => correct(artist, artist.less ? 'enough' : 'less')
						)}
						{@render action(Delete02Icon, t('discover.taste.forget'), false, () =>
							correct(artist, 'forget')
						)}
					</div>
				{/each}
			</section>
		{/if}
		<div class="min-w-0">
			{#if taste.styles.length}
				<section class="mb-8">
					<SectionHeading title={t('discover.taste.styles')} icon={MusicNote03Icon} />
					{#each taste.styles as s (s.name)}{@render bar(s.name, s.percent)}{/each}
				</section>
			{/if}
			{#if taste.day.length}
				<section>
					<SectionHeading title={t('discover.taste.hours')} icon={Clock01Icon} />
					{#each taste.day as d (d.name)}
						{@render bar(t(`discover.taste.${d.name}`), d.percent)}
					{/each}
				</section>
			{/if}
		</div>
	</div>
	<div class="mt-10"><LikedGenres onchange={load} /></div>
{/if}
