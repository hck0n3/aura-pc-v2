<script module lang="ts">
	import type { DownloadKind } from '$lib/api';
	// Module scope, so coming back lands on the tab you left.
	let lastTab: DownloadKind = 'offline';
</script>

<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// Everything downloaded and everything on its way: the songs kept offline, the MP3s, the videos.
	import { untrack } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		Alert02Icon,
		Cancel01Icon,
		Delete02Icon,
		DownloadCircle01Icon,
		Folder01Icon,
		MusicNote01Icon,
		PlayIcon,
		RefreshIcon,
		ShuffleIcon,
		Video01Icon
	} from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import type { Download } from '$lib/api';
	import * as AlertDialog from '$lib/components/ui/alert-dialog';
	import { Button } from '$lib/components/ui/button';
	import * as Tabs from '$lib/components/ui/tabs';
	import TrackFilter, { filterTracks } from '$lib/components/TrackFilter.svelte';
	import TrackRow from '$lib/components/TrackRow.svelte';
	import { downloads, failureReason, removeDownloads } from '$lib/downloads.svelte';
	import { seen } from '$lib/hidden.svelte';
	import { t } from '$lib/i18n.svelte';
	import { openAddToPlaylist, openPlayer, playback, toast } from '$lib/player.svelte';

	let tab = $state<DownloadKind>(lastTab);
	let query = $state('');
	$effect(() => {
		lastTab = tab;
	});

	const done = $derived(downloads.rows.filter((d) => d.status === 'done' && seen([d.song]).length));
	const of = (kind: DownloadKind) => done.filter((d) => d.kind === kind);
	const counts = $derived({
		offline: of('offline').length,
		mp3: of('mp3').length,
		video: of('video').length
	});
	// Opening on an empty tab while another holds the downloads reads as "nothing here". Only on the
	// way in: a tab emptied or picked while the page is open stays put.
	let placed = false;
	$effect(() => {
		if (placed || !done.length) return;
		placed = true;
		untrack(() => {
			if (!counts[tab]) tab = done[0].kind;
		});
	});
	const byId = $derived(new Map(of(tab).map((d) => [d.videoId, d])));
	const songs = $derived(filterTracks(of(tab).map((d) => d.song), query));
	/** What can be deleted: not the owner's files, for a guest. */
	const own = $derived(of(tab).filter((d) => !d.borrowed));
	const bytes = $derived(of(tab).reduce((n, d) => n + d.bytes, 0));
	const size = (n: number) =>
		n >= 1e9 ? `${(n / 1e9).toFixed(1)} GB` : `${Math.max(1, Math.round(n / 1e6))} MB`;

	// The one being made first, then the queue in order.
	const active = $derived(
		[...downloads.active]
			.reverse()
			.sort((a, b) => Number(b.status === 'running') - Number(a.status === 'running'))
	);
	const QUEUE_SHOWN = 6;

	// A long list mounts a page at a time, as in the Local tab.
	const PAGE = 100;
	let shown = $state(PAGE);
	$effect(() => {
		query;
		tab;
		untrack(() => (shown = PAGE));
	});
	function sentinel(el: HTMLElement) {
		const io = new IntersectionObserver((e) => {
			if (e.some((x) => x.isIntersecting)) shown += PAGE;
		});
		io.observe(el);
		return () => io.disconnect();
	}

	/** An MP3 plays from its file, so it is that file that is heard, connection or not. */
	const playable = () =>
		tab === 'mp3'
			? songs.map((s) => ({
					...s,
					video_id: api.LOCAL_SONG_PREFIX + byId.get(s.video_id)!.path,
					is_video: false,
					counterpart: undefined
				}))
			: songs;

	function play(start: number | null, shuffle = false) {
		if (!songs.length) return;
		if (tab === 'video') {
			if (start !== null) open(byId.get(songs[start].video_id)!, false);
			return;
		}
		openPlayer();
		api.playPlaylist(playable(), start, undefined, t('downloads.title'), shuffle);
	}

	const open = (d: Download, inFolder: boolean) =>
		api.openDownload(d.videoId, d.kind, inFolder).catch((e) => toast.error(String(e)));
	const nowId = $derived(playback.now?.videoId);
	const isNow = (id: string) =>
		nowId === id || (tab === 'mp3' && nowId === api.LOCAL_SONG_PREFIX + byId.get(id)?.path);

	let removing = $state<Download[] | null>(null);
	const ICON = { offline: DownloadCircle01Icon, mp3: MusicNote01Icon, video: Video01Icon };
	const ACTION =
		'flex h-8 w-8 shrink-0 cursor-pointer items-center justify-center rounded-full text-muted-foreground hover:bg-accent/10 hover:text-foreground';
</script>

{#snippet line(d: Download)}
	<HugeiconsIcon icon={ICON[d.kind]} class="h-5 w-5 shrink-0 text-muted-foreground" />
	<div class="min-w-0 flex-1">
		<p class="text-sm font-medium [overflow-wrap:anywhere]" {@attach fitName(d.song.title)}>{d.song.title}</p>
		<p class="truncate text-xs text-muted-foreground">
			{#if d.status === 'failed'}
				<span class="text-destructive">{failureReason(d)}</span>
			{:else if d.status === 'running'}
				{d.song.artists} · {downloads.percent(d)}%
			{:else}
				{d.song.artists} · {t('downloads.waiting')}
			{/if}
		</p>
		{#if d.status === 'running'}
			<span class="mt-1.5 block h-1 w-full overflow-hidden rounded-full bg-primary/15">
				<span class="block h-full rounded-full bg-primary" style="width: {downloads.percent(d)}%"
				></span>
			</span>
		{/if}
	</div>
{/snippet}

<div class="p-6">
	<div class="mb-6 flex flex-wrap items-center justify-between gap-3">
		<h1 class="font-heading text-2xl font-bold">{t('downloads.title')}</h1>
		<Button
			variant="outline"
			size="sm"
			class="gap-2"
			onclick={() => api.openDownloadFolder().catch((e) => toast.error(String(e)))}
		>
			<HugeiconsIcon icon={Folder01Icon} class="h-4 w-4" /> {t('downloads.open_folder')}
		</Button>
	</div>

	{#if active.length}
		<section class="mb-6 rounded-xl border bg-card/40 p-4">
			<div class="mb-2 flex items-center justify-between gap-3">
				<h2 class="text-sm font-medium">{t('downloads.in_progress', { count: active.length })}</h2>
				<Button variant="ghost" size="sm" onclick={() => removeDownloads(active)}>
					{t('downloads.cancel_all')}
				</Button>
			</div>
			{#each active.slice(0, QUEUE_SHOWN) as d (d.kind + d.videoId)}
				<div class="flex items-center gap-3 py-2">
					{@render line(d)}
					<button
						class={ACTION}
						title={t('downloads.cancel')}
						aria-label={t('downloads.cancel')}
						onclick={() => removeDownloads([d])}
					>
						<HugeiconsIcon icon={Cancel01Icon} class="h-4 w-4" />
					</button>
				</div>
			{/each}
			{#if active.length > QUEUE_SHOWN}
				<p class="pt-1 text-xs text-muted-foreground">
					{t('downloads.and_more', { count: active.length - QUEUE_SHOWN })}
				</p>
			{/if}
		</section>
	{/if}

	{#if downloads.failed.length}
		<section class="mb-6 rounded-xl border bg-card/40 p-4">
			<div class="mb-2 flex items-center justify-between gap-3">
				<h2 class="flex items-center gap-2 text-sm font-medium">
					<HugeiconsIcon icon={Alert02Icon} class="h-4 w-4 text-destructive" />
					{t('downloads.failed', { count: downloads.failed.length })}
				</h2>
				<div class="flex gap-1">
					<Button variant="ghost" size="sm" onclick={() => removeDownloads(downloads.failed)}>
						{t('downloads.dismiss')}
					</Button>
					<Button
						variant="outline"
						size="sm"
						class="gap-2"
						onclick={() => api.downloadsRetry(downloads.failed)}
					>
						<HugeiconsIcon icon={RefreshIcon} class="h-4 w-4" /> {t('downloads.retry_all')}
					</Button>
				</div>
			</div>
			<div class="max-h-72 overflow-y-auto">
				{#each downloads.failed as d (d.kind + d.videoId)}
					<div class="flex items-center gap-3 py-2">
						{@render line(d)}
						<button
							class={ACTION}
							title={t('common.retry')}
							aria-label={t('common.retry')}
							onclick={() => api.downloadsRetry([d])}
						>
							<HugeiconsIcon icon={RefreshIcon} class="h-4 w-4" />
						</button>
						<button
							class={ACTION}
							title={t('common.remove')}
							aria-label={t('common.remove')}
							onclick={() => removeDownloads([d])}
						>
							<HugeiconsIcon icon={Cancel01Icon} class="h-4 w-4" />
						</button>
					</div>
				{/each}
			</div>
		</section>
	{/if}

	<Tabs.Root bind:value={tab}>
		<div class="mb-4 flex flex-wrap items-center justify-between gap-3">
			<Tabs.List>
				<Tabs.Trigger value="offline">
					<HugeiconsIcon icon={DownloadCircle01Icon} class="h-4 w-4" />
					{t('downloads.tab_offline')} ({counts.offline})
				</Tabs.Trigger>
				<Tabs.Trigger value="mp3">
					<HugeiconsIcon icon={MusicNote01Icon} class="h-4 w-4" /> MP3 ({counts.mp3})
				</Tabs.Trigger>
				<Tabs.Trigger value="video">
					<HugeiconsIcon icon={Video01Icon} class="h-4 w-4" />
					{t('downloads.tab_video')} ({counts.video})
				</Tabs.Trigger>
			</Tabs.List>
			<TrackFilter bind:value={query} placeholder={t('common.search_your_music')} />
		</div>
	</Tabs.Root>

	{#if counts[tab]}
		<div class="mb-3 flex items-center gap-2">
			{#if tab !== 'video'}
				<Button size="sm" class="gap-2 rounded-full" disabled={!songs.length} onclick={() => play(null)}>
					<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" /> {t('common.play_all')}
				</Button>
				<Button
					size="sm"
					variant="outline"
					class="gap-2 rounded-full"
					disabled={!songs.length}
					onclick={() => play(null, true)}
				>
					<HugeiconsIcon icon={ShuffleIcon} class="h-4 w-4" /> {t('common.shuffle')}
				</Button>
			{/if}
			<span class="text-xs text-muted-foreground">{size(bytes)}</span>
			{#if own.length}
				<Button
					size="sm"
					variant="ghost"
					class="ml-auto gap-2 text-muted-foreground"
					onclick={() => (removing = own)}
				>
					<HugeiconsIcon icon={Delete02Icon} class="h-4 w-4" /> {t('downloads.delete_all')}
				</Button>
			{/if}
		</div>
		{#each songs.slice(0, shown) as song, i (tab + song.video_id)}
			{@const d = byId.get(song.video_id)!}
			<TrackRow
				{song}
				index={i}
				lazy
				active={isNow(song.video_id)}
				onplay={() => play(i)}
				onAdd={() => openAddToPlaylist(song)}
			>
				{#snippet trailing()}
					{#if d.kind !== 'offline'}
						<button
							class={ACTION}
							title={t('downloads.show_in_folder')}
							aria-label={t('downloads.show_in_folder')}
							onclick={(e) => {
								e.stopPropagation();
								open(d, true);
							}}
						>
							<HugeiconsIcon icon={Folder01Icon} class="h-4 w-4" />
						</button>
					{/if}
					{#if !d.borrowed}
						<button
							class="{ACTION} hover:text-destructive"
							title={t('common.delete')}
							aria-label={t('common.delete')}
							onclick={(e) => {
								e.stopPropagation();
								removing = [d];
							}}
						>
							<HugeiconsIcon icon={Delete02Icon} class="h-4 w-4" />
						</button>
					{/if}
				{/snippet}
			</TrackRow>
		{/each}
		{#if songs.length > shown}<div {@attach sentinel}></div>{/if}
	{:else}
		<p class="text-sm text-muted-foreground">
			{tab === 'offline'
				? t('downloads.empty_offline')
				: tab === 'mp3'
					? t('downloads.empty_mp3')
					: t('downloads.empty_video')}
		</p>
	{/if}
</div>

<AlertDialog.Root bind:open={() => !!removing, (o) => !o && (removing = null)}>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{t('downloads.remove_title')}</AlertDialog.Title>
			<AlertDialog.Description>
				{#if tab === 'offline'}
					{removing?.length === 1
						? t('downloads.remove_offline_confirm_one')
						: t('downloads.remove_offline_confirm', { count: removing?.length ?? 0 })}
				{:else}
					{removing?.length === 1
						? t('downloads.remove_file_confirm_one')
						: t('downloads.remove_file_confirm', { count: removing?.length ?? 0 })}
				{/if}
			</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{t('common.cancel')}</AlertDialog.Cancel>
			<AlertDialog.Action
				variant="destructive"
				onclick={() => {
					if (removing) removeDownloads(removing);
					removing = null;
				}}
			>
				{t('common.delete')}
			</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
