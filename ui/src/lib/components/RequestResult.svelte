<script lang="ts">
	// What a request found: this list and another option, searched for the first time it is opened.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		Cancel01Icon,
		Loading03Icon,
		PlayIcon,
		PlayListAddIcon,
		Tick02Icon
	} from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import * as Tabs from '$lib/components/ui/tabs';
	import TrackRow from './TrackRow.svelte';
	import TrackColumns, { ListColumns } from './TrackColumns.svelte';
	import * as api from '$lib/api';
	import type { MusicFound, MusicReason, SongItem } from '$lib/api';
	import { expectVideo, openAddToPlaylist, playback, refreshLocalPlaylists, toast } from '$lib/player.svelte';
	import { thumb } from '$lib/thumb';
	import { currentLocale, t, type TranslationKey } from '$lib/i18n.svelte';

	let { found }: { found: MusicFound } = $props();

	const REASONS: Record<MusicReason, TranslationKey> = {
		played: 'request.reason_played',
		knownArtist: 'request.reason_known_artist',
		newToYou: 'request.reason_new'
	};
	const SHOWN = 8;

	let tab = $state('this');
	let all = $state(false);
	// Derived, because `found` itself is a new object on every change, a song arriving included.
	const id = $derived(found.sourceId);
	$effect(() => {
		void id;
		tab = 'this';
		all = false;
	});
	// Opening it again after an empty answer tries again.
	function openTab(next: string) {
		tab = next;
		if (next === 'other') api.otherMusicRequest();
	}

	const other = $derived(found.other.kind === 'ready' ? found.other : null);
	const option = $derived(tab === 'other' ? other : found);
	const songs = $derived(option?.songs ?? []);
	const shown = $derived(all ? songs : songs.slice(0, SHOWN));
	const count = $derived(
		songs.length === 1 ? t('request.songs_one') : t('request.songs', { count: songs.length })
	);

	/** "Rock · Spanish · 1980–1989 · without Maná" */
	const understood = $derived.by(() => {
		const u = found.understood;
		if (!u) return '';
		const language =
			u.language && new Intl.DisplayNames(currentLocale.id.replace('_', '-'), { type: 'language' });
		const parts = [
			...u.styles,
			u.christian && t('request.understood_christian'),
			u.secular && t('request.understood_secular'),
			u.likeArtist && t('request.understood_like', { artist: u.likeArtist }),
			language && language.of(u.language!)?.replace(/^./, (c) => c.toUpperCase()),
			u.years && [...new Set(u.years)].join('–'),
			u.era && t(u.era === 'old' ? 'request.understood_old' : 'request.understood_new'),
			u.best && t('request.understood_best'),
			u.live && t(u.live === 'live' ? 'request.understood_live' : 'request.understood_no_live'),
			...u.excluded.map((what) => t('request.understood_without', { what })),
			u.count && t('request.songs', { count: u.count })
		];
		return t('request.understood', { what: parts.filter(Boolean).join(' · ') });
	});

	function play(start: number) {
		if (!option) return;
		expectVideo();
		api.playPlaylist(option.songs, start, option.sourceId, found.title);
	}

	async function save() {
		try {
			await api.saveMusicRequest(tab === 'other');
			await refreshLocalPlaylists();
		} catch (e) {
			toast(String(e));
		}
	}

	const note = (song: SongItem) => {
		const reason = found.reasons[song.video_id];
		return reason && t(REASONS[reason]);
	};

	const cols = new ListColumns(() => songs);
</script>

<section aria-label={found.title}>
	<div class="flex items-start gap-5">
		{#if songs[0]?.thumbnail}
			<img
				src={thumb(songs[0].thumbnail, 320)}
				alt=""
				class="h-36 w-36 shrink-0 rounded-2xl object-cover"
				draggable="false"
			/>
		{/if}
		<div class="min-w-0 flex-1">
			<h2 class="line-clamp-2 text-balance font-heading text-3xl font-bold tracking-tight">
				{tab === 'other'
					? t('request.other_option_title', { name: found.title })
					: t('request.playing_title', { name: found.title })}
			</h2>
			{#if songs.length}
				<p class="mt-1 text-sm font-medium text-foreground/80">{count}</p>
			{/if}
			{#if understood}
				<p class="mt-1 text-sm text-muted-foreground">{understood}</p>
			{/if}
			{#if found.relaxed && tab === 'this'}
				<p class="mt-1 text-sm text-primary">
					{t(
						found.focus === 'familiar' ? 'request.relaxed_familiar' : 'request.relaxed_discover'
					)}
				</p>
			{/if}
			<div class="mt-4 flex h-9 flex-wrap items-center gap-2 text-sm">
				{#if tab === 'other' && other}
					<Button onclick={() => play(0)}>
						<HugeiconsIcon icon={PlayIcon} data-icon="inline-start" />
						{t('request.play_option')}
					</Button>
				{/if}
				{#if option?.saved}
					<span class="flex items-center gap-1.5 font-medium text-primary">
						<HugeiconsIcon icon={Tick02Icon} class="h-4 w-4" />
						{t('request.saved')}
					</span>
				{:else if tab === 'this' && found.filling}
					<span class="flex items-center gap-2 text-muted-foreground" role="status">
						<HugeiconsIcon icon={Loading03Icon} class="h-4 w-4 animate-spin" />
						{t('request.filling')}
					</span>
				{:else if songs.length}
					<Button variant={tab === 'other' ? 'secondary' : 'default'} onclick={save}>
						<HugeiconsIcon icon={PlayListAddIcon} data-icon="inline-start" />
						{t('request.save')}
					</Button>
				{/if}
			</div>
		</div>
		<Button
			variant="ghost"
			size="icon"
			onclick={() => api.dismissMusicRequest()}
			aria-label={t('common.close')}
			title={t('common.close')}
		>
			<HugeiconsIcon icon={Cancel01Icon} />
		</Button>
	</div>

	<Tabs.Root value={tab} onValueChange={openTab} class="mt-6">
		<Tabs.List>
			<Tabs.Trigger value="this">{t('request.this_option')}</Tabs.Trigger>
			<Tabs.Trigger value="other">{t('request.other_option')}</Tabs.Trigger>
		</Tabs.List>
	</Tabs.Root>

	<div class="mt-3">
		{#if tab === 'other' && !other}
			<p class="flex items-center gap-2 py-8 text-sm text-muted-foreground" role="status">
				{#if found.other.kind === 'empty'}
					{t('request.other_option_empty')}
				{:else}
					<HugeiconsIcon icon={Loading03Icon} class="h-4 w-4 animate-spin" />
					{t('request.other_option_loading')}
				{/if}
			</p>
		{/if}
		<div bind:clientWidth={cols.px}>
			{#if shown.length}
				<TrackColumns available={cols.available} columns={cols.shown} sticky={false} trailing={tab === 'this' && !found.saved} />
			{/if}
			{#each shown as song, i (song.video_id)}
				<TrackRow
					{song}
					columns={cols.shown}
					index={i}
					note={note(song)}
					active={playback.now?.videoId === song.video_id}
					onplay={() => play(i)}
					onAdd={() => openAddToPlaylist(song)}
					trailing={tab === 'this' && !found.saved ? leaveOut : undefined}
				/>
				{#snippet leaveOut()}
					<button
						onclick={(e) => {
							e.stopPropagation();
							api.leaveOutOfMusicRequest(song.video_id);
						}}
						aria-label={t('request.remove_from_save')}
						title={t('request.remove_from_save')}
						class="invisible grid h-8 w-8 shrink-0 cursor-pointer place-items-center rounded-full text-muted-foreground hover:bg-muted hover:text-foreground group-focus-within:visible group-hover:visible"
					>
						<HugeiconsIcon icon={Cancel01Icon} class="h-4 w-4" />
					</button>
				{/snippet}
			{/each}
		</div>
		{#if songs.length > SHOWN}
			<Button variant="link" class="mt-1" onclick={() => (all = !all)}>
				{all ? t('request.show_less') : t('request.show_all', { count: songs.length })}
			</Button>
		{/if}
		{#if tab === 'this' && !found.saved && songs.length}
			<p class="mt-2 text-xs text-muted-foreground">{t('request.edit_hint')}</p>
		{/if}
	</div>
</section>
