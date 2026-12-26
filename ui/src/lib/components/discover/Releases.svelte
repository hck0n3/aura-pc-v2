<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	import { coverMissed } from '$lib/cover';
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Calendar03Icon, PlayIcon, Refresh01Icon } from '@hugeicons/core-free-icons';
	import MediaCard from '$lib/components/MediaCard.svelte';
	import MediaCardSkeleton from '$lib/components/MediaCardSkeleton.svelte';
	import SectionHeading from '$lib/components/SectionHeading.svelte';
	import { Button } from '$lib/components/ui/button';
	import { Switch } from '$lib/components/ui/switch';
	import * as api from '$lib/api';
	import type { BrowseItem, Release, SongItem } from '$lib/api';
	import { followSavedArtists, openPlayer, toast } from '$lib/player.svelte';
	import { hiddenArtist, seen } from '$lib/hidden.svelte';
	import { currentLocale, t } from '$lib/i18n.svelte';

	/** Releases "Play all" queues. Each is a request of its own. */
	const PLAYS = 25;
	const AT_ONCE = 4;

	let read = $state.raw<api.Radar | null>(null);
	const allowed = (r: Release) =>
		!hiddenArtist(r.artistId, r.artist) && !!seen([card(r)]).length;
	const radar = $derived(
		read && { ...read, out: read.out.filter(allowed), upcoming: read.upcoming.filter(allowed) }
	);
	let notify = $state(true);
	let starting = $state(false);

	async function load() {
		read = await api.getRadar().catch(() => read);
	}
	onMount(() => {
		load();
		followSavedArtists()
			.then((r) => (read = r))
			.catch(() => {});
		api.getSettings()
			.then((s) => (notify = s.radar_notifications !== 'false'))
			.catch(() => {});
		const un = api.onRadarChanged(load);
		return () => un.then((f) => f());
	});

	async function refresh() {
		if (!read || read.refreshing) return;
		read = { ...read, refreshing: true };
		try {
			read = await api.refreshRadar();
		} catch (e) {
			read = { ...read, refreshing: false };
			toast.error(String(e));
		}
	}

	function setNotify(on: boolean) {
		notify = on;
		api.setSetting('radar_notifications', String(on)).catch((e) => {
			notify = !on;
			toast.error(String(e));
		});
	}

	// The date has no time of day: read as the reader's own midnight, not Greenwich's.
	const day = (date: string) =>
		new Date(`${date}T00:00`).toLocaleDateString(currentLocale.id.replace('_', '-'), {
			day: 'numeric',
			month: 'short'
		});
	const about = (r: Release) =>
		[r.artist, t(`discover.radar.${r.kind}`), r.date ? day(r.date) : ''].filter(Boolean).join(' · ');
	const card = (r: Release): BrowseItem => ({
		kind: 'album',
		id: r.albumId!,
		title: r.title,
		subtitle: about(r),
		thumbnail: r.thumbnail ?? undefined
	});
	const onMusic = $derived(radar?.out.filter((r) => r.albumId) ?? []);

	const updated = $derived.by(() => {
		if (!radar?.updatedAt) return '';
		const at = new Date(radar.updatedAt * 1000);
		const today = at.toDateString() === new Date().toDateString();
		const time = at.toLocaleString(currentLocale.id.replace('_', '-'), {
			...(today ? {} : { day: 'numeric', month: 'short' }),
			hour: 'numeric',
			minute: '2-digit'
		});
		return t('discover.radar.updated', { time });
	});

	async function playAll() {
		if (starting) return;
		starting = true;
		try {
			const ids = onMusic.slice(0, PLAYS).map((r) => r.albumId!);
			const songs: SongItem[] = [];
			for (let i = 0; i < ids.length; i += AT_ONCE) {
				const some = await Promise.allSettled(ids.slice(i, i + AT_ONCE).map(api.getAlbum));
				for (const a of some) if (a.status === 'fulfilled') songs.push(...a.value.items);
			}
			// A single is often on the album that follows it.
			const once = [...new Map(songs.map((s) => [s.video_id, s])).values()];
			if (!once.length) return toast.error(t('toasts.could_not_play'));
			openPlayer();
			await api.playPlaylist(once, 0, undefined, t('discover.tabs.releases'));
		} catch (e) {
			toast.error(String(e));
		} finally {
			starting = false;
		}
	}
</script>

<div class="mb-5 flex flex-wrap items-center gap-3">
	<div class="min-w-0 flex-1">
		<p class="text-sm text-muted-foreground">{t('discover.radar.subtitle')}</p>
		{#if radar?.following}
			<p class="mt-0.5 text-xs text-muted-foreground tabular-nums">
				{[
					radar.following === 1
						? t('discover.radar.following_one')
						: t('discover.radar.following', { count: radar.following }),
					radar.refreshing ? t('discover.radar.refreshing') : updated
				]
					.filter(Boolean)
					.join(' · ')}
			</p>
		{/if}
	</div>
	<label class="flex cursor-pointer items-center gap-2 text-sm text-muted-foreground">
		{t('discover.radar.notify')}
		<Switch size="sm" checked={notify} onCheckedChange={setNotify} />
	</label>
	<Button
		variant="ghost"
		size="icon"
		class="text-muted-foreground"
		aria-label={t('common.refresh')}
		title={t('common.refresh')}
		disabled={!radar?.following || radar.refreshing}
		onclick={refresh}
	>
		<HugeiconsIcon
			icon={Refresh01Icon}
			class="h-5 w-5 {radar?.refreshing ? 'animate-spin' : ''}"
		/>
	</Button>
	<Button class="gap-2 rounded-full" disabled={!onMusic.length || starting} onclick={playAll}>
		<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" />
		{starting ? t('common.loading') : t('discover.radar.play_all')}
	</Button>
</div>

{#if !radar || (radar.refreshing && !radar.out.length && !radar.upcoming.length)}
	<div class="card-grid">
		{#each Array(12) as _, i (i)}<MediaCardSkeleton />{/each}
	</div>
{:else}
	{#if radar.upcoming.length}
		<section class="mb-8">
			<SectionHeading title={t('discover.radar.upcoming')} icon={Calendar03Icon} />
			<div class="grid gap-2 sm:grid-cols-2 xl:grid-cols-3">
				{#each radar.upcoming as r (r.id)}
					<div class="flex items-center gap-3 rounded-xl border bg-card/40 p-2">
						{#if r.thumbnail}
							<img src={r.thumbnail} alt="" loading="lazy" onerror={coverMissed} class="h-12 w-12 rounded-lg object-cover" />
						{:else}
							<div class="h-12 w-12 rounded-lg bg-muted"></div>
						{/if}
						<div class="min-w-0 flex-1">
							<p class="text-sm font-medium [overflow-wrap:anywhere]" {@attach fitName(r.title)}>{r.title}</p>
							<p class="truncate text-xs text-muted-foreground">{about(r)}</p>
						</div>
					</div>
				{/each}
			</div>
		</section>
	{/if}
	{#if radar.out.length}
		<div class="card-grid content-in">
			{#each radar.out as r (r.id)}
				{#if r.albumId}
					<MediaCard item={card(r)} />
				{:else}
					<!-- Out, but not found on YouTube Music: the search page is the way to it. -->
					<a
						href="/search?q={encodeURIComponent(`${r.artist} ${r.title}`)}"
						class="block rounded-xl p-2 transition hover:bg-accent/10"
					>
						{#if r.thumbnail}
							<img src={r.thumbnail} alt="" loading="lazy" onerror={coverMissed} class="aspect-square w-full rounded-lg object-cover" />
						{:else}
							<div class="aspect-square w-full rounded-lg bg-muted"></div>
						{/if}
						<p class="mt-2 text-sm font-medium [overflow-wrap:anywhere]" {@attach fitName(r.title)}>{r.title}</p>
						<p class="truncate text-xs text-muted-foreground">{about(r)}</p>
					</a>
				{/if}
			{/each}
		</div>
	{:else if !radar.upcoming.length}
		<p class="text-sm text-muted-foreground">
			{radar.following ? t('discover.radar.empty') : t('discover.radar.follow_nobody')}
		</p>
	{/if}
{/if}
