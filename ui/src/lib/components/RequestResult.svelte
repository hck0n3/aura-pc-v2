<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// What a request found: this list and another option, searched for the first time it is opened.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		Cancel01Icon,
		Loading03Icon,
		SparklesIcon,
		PlayListAddIcon,
		Tick02Icon
	} from '@hugeicons/core-free-icons';
	import type { Snippet } from 'svelte';
	import { Button } from '$lib/components/ui/button';
	import PlayBadge from './PlayBadge.svelte';
	import TrackRow from './TrackRow.svelte';
	import * as api from '$lib/api';
	import type { MusicFound, MusicReason, SongItem } from '$lib/api';
	import { expectVideo, openAddToPlaylist, playback, refreshLocalPlaylists, toast } from '$lib/player.svelte';
	import { thumb } from '$lib/thumb';
	import { currentLocale, t, type TranslationKey } from '$lib/i18n.svelte';

	/** `adjust`: the ways to change the result, under its buttons. */
	let { found, adjust }: { found: MusicFound; adjust: Snippet } = $props();

	const REASONS: Record<MusicReason, TranslationKey> = {
		played: 'request.reason_played',
		knownArtist: 'request.reason_known_artist',
		newToYou: 'request.reason_new'
	};
	const SHOWN = 7;
	const OPTIONS = [
		['this', 'request.this_option'],
		['other', 'request.other_option']
	] as const;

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

	/** Its music is what sounds: the badge stops it and goes on, instead of starting over. */
	const sounding = $derived(songs.some((s) => s.video_id === playback.now?.videoId));
	const playing = $derived(sounding && !playback.paused);
	const main = () => (sounding ? api.togglePause() : play(0));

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
</script>

<section aria-label={found.title} class="grid items-start gap-8 lg:grid-cols-[minmax(0,1fr)_minmax(0,1.05fr)]">
	<div class="min-w-0">
		<p class="flex items-center gap-2 text-xs font-bold uppercase tracking-[0.14em] text-foreground/85">
			<HugeiconsIcon icon={SparklesIcon} class="h-4 w-4 text-primary" />
			{t('request.result_kicker')}
		</p>
		<h1
			{@attach fitName(tab === 'other' ? t('request.other_option_title', { name: found.title }) : found.title, 3)}
			class="mt-3 text-balance pb-[0.12em] first-letter:uppercase font-heading text-5xl font-black leading-[1.02] tracking-[-0.035em] xl:text-6xl 2xl:text-7xl"
		>
			{tab === 'other' ? t('request.other_option_title', { name: found.title }) : found.title}
		</h1>
		<p class="mt-2 font-semibold text-foreground/85">
			{[songs.length && count, understood].filter(Boolean).join(' · ')}
		</p>
		{#if found.relaxed && tab === 'this'}
			<p class="mt-1 text-sm text-primary">
				{t(found.focus === 'familiar' ? 'request.relaxed_familiar' : 'request.relaxed_discover')}
			</p>
		{/if}
		<div class="mt-6 flex min-h-20 flex-wrap items-center gap-4">
			{#if songs.length}
				<PlayBadge
					label={t(
						playing ? 'player.pause' : tab === 'other' ? 'request.play_option' : 'player.play'
					)}
					{playing}
					onclick={main}
				/>
			{/if}
			{#if option?.saved}
				<span class="flex items-center gap-1.5 font-medium text-primary">
					<HugeiconsIcon icon={Tick02Icon} class="h-4 w-4" />
					{t('request.saved')}
				</span>
			{:else if tab === 'this' && found.filling}
				<span class="flex items-center gap-2 text-foreground/75" role="status">
					<HugeiconsIcon icon={Loading03Icon} class="h-4 w-4 animate-spin" />
					{t('request.filling')}
				</span>
			{:else if songs.length}
				<Button class="h-12 rounded-full px-6! text-[15px] font-bold" onclick={save}>
					<HugeiconsIcon icon={PlayListAddIcon} data-icon="inline-start" />
					{t('request.save')}
				</Button>
			{/if}
		</div>
		{@render adjust()}
	</div>

	<div class="stage-glass min-w-0 rounded-3xl p-3">
		<div class="mb-2 flex items-center gap-2 px-1.5 pt-1">
			<div class="flex flex-1 gap-2" role="radiogroup" aria-label={found.title}>
				{#each OPTIONS as [option, label] (option)}
					<button
						role="radio"
						aria-checked={tab === option}
						onclick={() => openTab(option)}
						class="cursor-pointer rounded-full px-4 py-1.5 text-sm font-semibold transition-colors {tab ===
						option
							? 'bg-primary text-primary-foreground'
							: 'bg-foreground/10 text-foreground/80 hover:bg-foreground/15 hover:text-foreground'}"
					>
						{t(label)}
					</button>
				{/each}
			</div>
			{#if songs.length > SHOWN}
				<Button variant="link" size="sm" onclick={() => (all = !all)}>
					{all ? t('request.show_less') : t('request.show_all', { count: songs.length })}
				</Button>
			{/if}
			<Button
				variant="ghost"
				size="icon"
				class="rounded-full"
				onclick={() => api.dismissMusicRequest()}
				aria-label={t('common.close')}
				title={t('common.close')}
			>
				<HugeiconsIcon icon={Cancel01Icon} />
			</Button>
		</div>
		{#if tab === 'other' && !other}
			<p class="flex items-center gap-2 px-3 py-10 text-sm text-foreground/75" role="status">
				{#if found.other.kind === 'empty'}
					{t('request.other_option_empty')}
				{:else}
					<HugeiconsIcon icon={Loading03Icon} class="h-4 w-4 animate-spin" />
					{t('request.other_option_loading')}
				{/if}
			</p>
		{/if}
		{#each shown as song, i (song.video_id)}
			<TrackRow
				{song}
				compact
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
		{#if tab === 'this' && !found.saved && songs.length}
			<p class="px-3 pb-1 pt-2 text-xs text-foreground/65">{t('request.edit_hint')}</p>
		{/if}
	</div>
</section>
