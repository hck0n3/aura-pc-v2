<script lang="ts">
	// The one download window, for a song and for a list: what to make (offline, MP3, video), then
	// for a list which songs, then it starts. Same steps and same defaults as Aura on Android.
	// Opened with `openDownload` / `openDownloadList`, mounted once in the layout.
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		CheckListIcon,
		Delete02Icon,
		DownloadCircle01Icon,
		MusicNote01Icon,
		Playlist02Icon,
		Tick02Icon,
		Video01Icon
	} from '@hugeicons/core-free-icons';
	import type { DownloadKind, SongItem } from '$lib/api';
	import * as Dialog from '$lib/components/ui/dialog';
	import { Button } from '$lib/components/ui/button';
	import { Checkbox } from '$lib/components/ui/checkbox';
	import { Switch } from '$lib/components/ui/switch';
	import {
		download,
		downloadDialog as dlg,
		downloads,
		hasVideo,
		initDownloads,
		removeDownloads,
		setAutoDownload
	} from '$lib/downloads.svelte';
	import { library, savedIn } from '$lib/player.svelte';
	import { t } from '$lib/i18n.svelte';

	onMount(initDownloads);

	let step = $state<'format' | 'scope' | 'pick' | 'remove'>('format');
	let kind = $state<DownloadKind>('offline');
	let picked = $state<Set<number>>(new Set());

	$effect(() => {
		if (!dlg.open) return;
		step = 'format';
		picked = new Set();
	});

	const single = $derived(dlg.songs.length === 1 ? dlg.songs[0] : null);
	const videos = $derived(dlg.songs.filter(hasVideo));
	/** What the chosen format can take. */
	const songs = $derived(kind === 'video' ? videos : dlg.songs);

	/** The offline copies that can be removed: a guest can't take away the owner's. */
	const offline = $derived(
		dlg.songs.filter((s) => {
			const d = downloads.get(s.video_id, 'offline');
			return d && !(d.borrowed && d.status === 'done');
		})
	);
	const offlineBusy = $derived(
		!!single &&
			['queued', 'running'].includes(downloads.get(single.video_id, 'offline')?.status ?? '')
	);
	const allOffline = $derived(
		dlg.songs.length > 0 &&
			dlg.songs.every((s) => downloads.get(s.video_id, 'offline')?.status === 'done')
	);

	// A song already on this computer says so, and in which of the user's playlists it is.
	const made = $derived(
		!single
			? []
			: (['offline', 'mp3', 'video'] as const).filter(
					(k) => downloads.get(single.video_id, k)?.status === 'done'
				)
	);
	const LABEL = {
		offline: 'downloads.kind_offline',
		mp3: 'downloads.kind_mp3',
		video: 'downloads.kind_video'
	} as const;
	const inLists = $derived.by(() => {
		const ids = single ? (savedIn.map[single.video_id] ?? []) : [];
		const names = ids.flatMap((id) => {
			const bare = id.replace(/^VL/, '');
			return library.items.find((i) => i.id.replace(/^VL/, '') === bare)?.title ?? [];
		});
		const more = names.length - 4;
		return names.slice(0, 4).join(', ') + (more > 0 ? ` ${t('downloads.and_more', { count: more })}` : '');
	});

	function choose(k: DownloadKind) {
		kind = k;
		if (single) start([single]);
		else step = 'scope';
	}

	function start(list: SongItem[]) {
		dlg.open = false;
		download(list, kind, dlg.listId
			? { id: dlg.listId, title: dlg.title, thumbnail: dlg.thumbnail }
			: undefined);
	}

	function toggle(i: number) {
		const next = new Set(picked);
		if (!next.delete(i)) next.add(i);
		picked = next;
	}

	function remove() {
		dlg.open = false;
		removeDownloads(offline.map((s) => ({ videoId: s.video_id, kind: 'offline' })));
	}

	const ROW =
		'flex w-full cursor-pointer items-center gap-3 rounded-lg px-3 py-2.5 text-left hover:bg-accent/10';
</script>

{#snippet option(icon: typeof MusicNote01Icon, title: string, desc: string, onclick: () => void)}
	<button class={ROW} {onclick}>
		<HugeiconsIcon {icon} class="h-5 w-5 shrink-0 text-primary" />
		<span class="min-w-0">
			<span class="block text-sm font-medium">{title}</span>
			<span class="block text-xs text-muted-foreground">{desc}</span>
		</span>
	</button>
{/snippet}

<Dialog.Root bind:open={dlg.open}>
	<Dialog.Content class="flex max-h-[80vh] flex-col sm:max-w-md">
		<Dialog.Header>
			<Dialog.Title>
				{step === 'remove' ? t('downloads.remove_title') : t('downloads.dialog_title')}
			</Dialog.Title>
			<Dialog.Description class="wrap-anywhere">{dlg.title}</Dialog.Description>
		</Dialog.Header>

		{#if dlg.loading}
			<p class="py-6 text-center text-sm text-muted-foreground">{t('common.loading')}</p>
		{:else if !dlg.songs.length}
			<p class="py-6 text-center text-sm text-muted-foreground">{t('downloads.nothing_here')}</p>
		{:else if step === 'format'}
			{#if made.length}
				<div class="rounded-lg bg-primary/10 px-3 py-2.5 text-xs">
					<p class="flex items-center gap-2 text-sm font-medium text-primary">
						<HugeiconsIcon icon={Tick02Icon} class="h-4 w-4 shrink-0" />
						{t('downloads.already')}
					</p>
					<p class="mt-1 text-muted-foreground">
						{t('downloads.available_as', { kinds: made.map((k) => t(LABEL[k])).join(' · ') })}
					</p>
					{#if inLists}
						<p class="text-muted-foreground">{t('downloads.in_lists', { names: inLists })}</p>
					{/if}
				</div>
			{/if}
			<div class="-mx-1 flex flex-col">
				{#if !allOffline && !offlineBusy}
					{@render option(
						DownloadCircle01Icon,
						t('downloads.offline'),
						t('downloads.offline_desc'),
						() => choose('offline')
					)}
				{/if}
				{@render option(MusicNote01Icon, t('downloads.mp3'), t('downloads.mp3_desc'), () =>
					choose('mp3')
				)}
				{#if videos.length}
					{@render option(Video01Icon, t('downloads.video'), t('downloads.video_desc'), () =>
						choose('video')
					)}
				{:else if single}
					<p class="px-3 py-2 text-xs text-muted-foreground">{t('downloads.no_video')}</p>
				{/if}
				{#if offline.length}
					{@render option(
						Delete02Icon,
						offlineBusy ? t('downloads.cancel') : t('downloads.remove_offline'),
						t('downloads.remove_offline_desc'),
						() => (step = 'remove')
					)}
				{/if}
			</div>
			{#if dlg.playlistId}
				{@const id = dlg.playlistId}
				<label class="flex cursor-pointer items-center justify-between gap-4 border-t pt-4">
					<span>
						<span class="block text-sm font-medium">{t('downloads.auto')}</span>
						<span class="block text-xs text-muted-foreground">{t('downloads.auto_desc')}</span>
					</span>
					<Switch
						checked={downloads.auto.includes(id)}
						onCheckedChange={(on) => setAutoDownload(id, on)}
					/>
				</label>
			{/if}
		{:else if step === 'scope'}
			{#if kind === 'video' && videos.length < dlg.songs.length}
				<p class="text-xs text-muted-foreground">
					{t('downloads.only_with_video', { count: videos.length })}
				</p>
			{/if}
			<div class="-mx-1 flex flex-col">
				{@render option(
					Playlist02Icon,
					t('downloads.all', { count: songs.length }),
					t('downloads.all_desc'),
					() => start(songs)
				)}
				{@render option(CheckListIcon, t('downloads.pick'), t('downloads.pick_desc'), () => {
					picked = new Set();
					step = 'pick';
				})}
			</div>
			<Dialog.Footer>
				<Button variant="ghost" onclick={() => (step = 'format')}>{t('common.back')}</Button>
			</Dialog.Footer>
		{:else if step === 'pick'}
			<Button
				variant="ghost"
				size="sm"
				class="self-start"
				onclick={() =>
					(picked = picked.size === songs.length ? new Set() : new Set(songs.keys()))}
			>
				{picked.size === songs.length ? t('downloads.select_none') : t('downloads.select_all')}
			</Button>
			<div class="-mx-1 min-h-0 flex-1 overflow-y-auto">
				{#each songs as song, i (i)}
					<!-- content-visibility: a playlist of thousands mounts here whole. -->
					<label
						class="flex cursor-pointer items-center gap-3 rounded-lg px-3 py-2 [contain-intrinsic-size:auto_52px] [content-visibility:auto] hover:bg-accent/10"
					>
						<Checkbox checked={picked.has(i)} onCheckedChange={() => toggle(i)} />
						<span class="min-w-0 flex-1">
							<span class="block wrap-anywhere text-sm">{song.title}</span>
							<span class="block wrap-anywhere text-xs text-muted-foreground">{song.artists}</span>
						</span>
						{#if downloads.get(song.video_id, kind)?.status === 'done'}
							<HugeiconsIcon icon={Tick02Icon} class="h-4 w-4 shrink-0 text-primary" />
						{/if}
					</label>
				{/each}
			</div>
			<Dialog.Footer>
				<Button variant="ghost" onclick={() => (step = 'scope')}>{t('common.back')}</Button>
				<Button
					disabled={!picked.size}
					onclick={() => start(songs.filter((_, i) => picked.has(i)))}
				>
					{t('downloads.start', { count: picked.size })}
				</Button>
			</Dialog.Footer>
		{:else}
			<p class="text-sm text-muted-foreground">
				{offline.length === 1
					? t('downloads.remove_offline_confirm_one')
					: t('downloads.remove_offline_confirm', { count: offline.length })}
			</p>
			<Dialog.Footer>
				<Button variant="ghost" onclick={() => (step = 'format')}>{t('common.back')}</Button>
				<Button variant="destructive" onclick={remove}>
					{offlineBusy ? t('downloads.cancel') : t('common.delete')}
				</Button>
			</Dialog.Footer>
		{/if}
	</Dialog.Content>
</Dialog.Root>
