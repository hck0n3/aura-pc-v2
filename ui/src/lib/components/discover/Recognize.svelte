<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	import { coverMissed } from '$lib/cover';
	import { onMount } from 'svelte';
	import { goto } from '$app/navigation';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		Cancel01Icon,
		FavouriteIcon,
		HistoryIcon,
		Mic01Icon,
		PlayIcon,
		PlayListAddIcon,
		Search01Icon,
		UserListIcon,
		Vynil02Icon
	} from '@hugeicons/core-free-icons';
	import SectionHeading from '$lib/components/SectionHeading.svelte';
	import { Button } from '$lib/components/ui/button';
	import * as api from '$lib/api';
	import type { RecognizedSong, SongItem } from '$lib/api';
	import { record, type Recording } from '$lib/microphone';
	import { openAddToPlaylist, playSong, setRating, toast } from '$lib/player.svelte';
	import { albumPage, artistPage } from '$lib/songlinks.svelte';
	import { currentLocale, t } from '$lib/i18n.svelte';

	/** Seconds of sound each try is made with: most songs are named by the first or the second. */
	const TRIES = [3, 5, 8, 12];

	type Trouble = 'none' | 'silent' | 'offline' | 'denied' | 'no_microphone';
	let listening = $state(false);
	let naming = $state(false);
	let level = $state(0);
	let found = $state.raw<RecognizedSong | null>(null);
	let trouble = $state<Trouble | null>(null);
	let history = $state.raw<RecognizedSong[]>([]);

	let recording: Recording | null = null;
	// Bumped by every start and stop: what an older one was waiting for no longer matters.
	let turn = 0;

	onMount(() => {
		api.recognizedSongs()
			.then((l) => (history = l))
			.catch(() => {});
		return stop;
	});

	function stop() {
		turn++;
		recording?.stop();
		recording = null;
		listening = naming = false;
		level = 0;
	}

	async function start() {
		stop();
		const mine = ++turn;
		listening = true;
		found = null;
		trouble = null;
		let answer: api.Recognition = { kind: 'unknown' };
		try {
			const mic = await record((l) => mine === turn && (level = l));
			if (mine !== turn) return mic.stop();
			recording = mic;
			for (const seconds of TRIES) {
				const sound = await mic.first(seconds);
				if (mine !== turn) return;
				naming = true;
				answer = await api.recognizeSong(sound);
				if (mine !== turn) return;
				naming = false;
				if (answer.kind === 'found' || answer.kind === 'offline') break;
			}
		} catch (e) {
			if (mine !== turn) return;
			stop();
			const name = e instanceof DOMException ? e.name : '';
			if (name === 'NotFoundError') trouble = 'no_microphone';
			else if (name === 'NotAllowedError' || name === 'NotReadableError') trouble = 'denied';
			else toast.error(String(e));
			return;
		}
		stop();
		if (answer.kind === 'found') {
			found = answer.song;
			history = await api.recognizedSongs().catch(() => history);
		} else trouble = answer.kind === 'unknown' ? 'none' : answer.kind;
	}

	/** One lookup at a time, and the row it is for says so. */
	let finding = $state<number | null>(null);
	async function withSong(song: RecognizedSong, act: (s: SongItem) => unknown) {
		if (finding !== null) return;
		finding = song.id;
		try {
			const hit = await api.findSong(song.title, song.artist);
			if (hit) await act(hit);
			else toast(t('discover.listen.not_on_music'));
		} catch (e) {
			toast.error(String(e));
		} finally {
			finding = null;
		}
	}
	const play = (song: RecognizedSong) => {
		stop();
		return withSong(song, playSong);
	};
	const like = (song: RecognizedSong) =>
		withSong(song, async (s) => {
			await setRating(s, 'like');
			toast.success(t('discover.listen.liked'));
		});

	/** Opens a page of the song. One YouTube Music doesn't have still leads to the search page. */
	async function open(song: RecognizedSong, page: (s: SongItem | null) => Promise<string>) {
		if (finding !== null) return;
		finding = song.id;
		const mine = turn;
		try {
			const href = await page(await api.findSong(song.title, song.artist));
			// Left the screen or listening again: the page is no longer wanted.
			if (mine === turn) await goto(href);
		} catch (e) {
			if (mine === turn) toast.error(String(e));
		} finally {
			finding = null;
		}
	}
	const goToArtist = (song: RecognizedSong) => open(song, (s) => artistPage(s, song.artist || song.title));
	const goToAlbum = (song: RecognizedSong) =>
		open(song, (s) => albumPage(s, song.album ?? song.title, song.artist));

	async function forget(id?: number) {
		try {
			history = await api.forgetRecognized(id);
		} catch (e) {
			toast.error(String(e));
		}
	}

	const when = (at: number) =>
		new Date(at * 1000).toLocaleString(currentLocale.id.replace('_', '-'), {
			day: 'numeric',
			month: 'short',
			hour: 'numeric',
			minute: '2-digit'
		});
	const searchFor = (s: RecognizedSong) =>
		`/search?q=${encodeURIComponent(`${s.title} ${s.artist}`)}`;
	// Loudness, not amplitude: a quiet room and a loud song are both somewhere on it.
	const ring = $derived(1 + Math.min(0.35, Math.sqrt(level) * 0.6));
</script>

{#snippet cover(song: RecognizedSong, size: string)}
	{#if song.cover}
		<img src={song.cover} alt="" loading="lazy" onerror={coverMissed} class="{size} shrink-0 rounded-xl object-cover" />
	{:else}
		<div class="{size} shrink-0 rounded-xl bg-muted"></div>
	{/if}
{/snippet}

<div class="mb-8 flex flex-col items-center gap-5 rounded-2xl border bg-card/40 px-6 py-10 text-center">
	{#if found}
		<p class="text-sm font-medium text-primary">{t('discover.listen.found')}</p>
		{@render cover(found, 'h-40 w-40 shadow-lg')}
		<div class="w-full">
			<h2 class="font-heading text-2xl font-bold tracking-tight [overflow-wrap:anywhere]" {@attach fitName(found.title)}>{found.title}</h2>
			<p class="truncate text-sm text-muted-foreground">
				{[found.artist, found.album].filter(Boolean).join(' · ')}
			</p>
		</div>
		<div class="flex flex-wrap items-center justify-center gap-2">
			<Button class="gap-2 rounded-full" disabled={finding !== null} onclick={() => play(found!)}>
				<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" />
				{t('discover.listen.play')}
			</Button>
			<Button
				variant="outline"
				class="gap-2 rounded-full"
				disabled={finding !== null}
				onclick={() => like(found!)}
			>
				<HugeiconsIcon icon={FavouriteIcon} class="h-4 w-4" />
				{t('discover.listen.like')}
			</Button>
			<Button
				variant="outline"
				class="gap-2 rounded-full"
				disabled={finding !== null}
				onclick={() => withSong(found!, openAddToPlaylist)}
			>
				<HugeiconsIcon icon={PlayListAddIcon} class="h-4 w-4" />
				{t('discover.listen.add')}
			</Button>
			<Button
				variant="outline"
				class="gap-2 rounded-full"
				disabled={finding !== null}
				onclick={() => goToArtist(found!)}
			>
				<HugeiconsIcon icon={UserListIcon} class="h-4 w-4" />
				{t('player.go_to_artist')}
			</Button>
			<Button
				variant="outline"
				class="gap-2 rounded-full"
				disabled={finding !== null}
				onclick={() => goToAlbum(found!)}
			>
				<HugeiconsIcon icon={Vynil02Icon} class="h-4 w-4" />
				{t('player.go_to_album')}
			</Button>
			<Button variant="ghost" class="gap-2 rounded-full" href={searchFor(found)}>
				<HugeiconsIcon icon={Search01Icon} class="h-4 w-4" />
				{t('discover.listen.search')}
			</Button>
		</div>
		<Button variant="ghost" size="sm" class="gap-2" onclick={start}>
			<HugeiconsIcon icon={Mic01Icon} class="h-4 w-4" />
			{t('discover.listen.again')}
		</Button>
	{:else}
		<div class="relative flex h-28 w-28 items-center justify-center">
			{#if listening}
				<span
					class="absolute inset-0 rounded-full bg-primary/20 transition-transform duration-100"
					style="transform:scale({ring})"
				></span>
			{/if}
			<button
				class="relative flex h-24 w-24 cursor-pointer items-center justify-center rounded-full bg-primary text-primary-foreground shadow-lg transition hover:opacity-90 focus-visible:ring-[3px] focus-visible:ring-ring/50 focus-visible:outline-none"
				aria-label={listening ? t('discover.listen.stop') : t('discover.listen.start')}
				onclick={() => (listening ? stop() : start())}
			>
				<HugeiconsIcon icon={Mic01Icon} class="h-10 w-10" />
			</button>
		</div>
		<div aria-live="polite">
			<p class="font-heading text-lg font-semibold">
				{listening
					? naming
						? t('discover.listen.naming')
						: t('discover.listen.listening')
					: trouble
						? t('discover.listen.again')
						: t('discover.listen.start')}
			</p>
			<p class="mx-auto mt-1 max-w-md text-sm text-muted-foreground">
				{trouble ? t(`discover.listen.${trouble}`) : t('discover.listen.subtitle')}
			</p>
		</div>
		{#if listening}
			<Button variant="outline" size="sm" onclick={stop}>{t('discover.listen.stop')}</Button>
		{/if}
		<p class="text-xs text-muted-foreground">{t('discover.listen.privacy')}</p>
	{/if}
</div>

<SectionHeading title={t('discover.listen.history')} icon={HistoryIcon}>
	{#if history.length}
		<Button variant="ghost" size="sm" class="ml-auto" onclick={() => forget()}>
			{t('discover.listen.clear')}
		</Button>
	{/if}
</SectionHeading>
{#each history as song (song.id)}
	<div class="group flex items-center gap-1 rounded-xl pr-1 transition hover:bg-accent/10">
		<button
			class="flex min-w-0 flex-1 cursor-pointer items-center gap-3 rounded-xl p-2 text-left {finding ===
			song.id
				? 'animate-pulse'
				: ''}"
			title={t('discover.listen.play')}
			onclick={() => play(song)}
		>
			{@render cover(song, 'h-11 w-11')}
			<span class="min-w-0 flex-1">
				<span class="block text-sm font-medium [overflow-wrap:anywhere]" {@attach fitName(song.title)}>{song.title}</span>
				<span class="block truncate text-xs text-muted-foreground">
					{[song.artist, when(song.at)].filter(Boolean).join(' · ')}
				</span>
			</span>
		</button>
		<button
			class="flex h-9 w-9 shrink-0 cursor-pointer items-center justify-center rounded-full text-muted-foreground transition hover:bg-muted hover:text-foreground"
			aria-label={t('discover.listen.forget')}
			title={t('discover.listen.forget')}
			onclick={() => forget(song.id)}
		>
			<HugeiconsIcon icon={Cancel01Icon} class="h-4 w-4" />
		</button>
	</div>
{:else}
	<p class="text-sm text-muted-foreground">{t('discover.listen.history_empty')}</p>
{/each}
