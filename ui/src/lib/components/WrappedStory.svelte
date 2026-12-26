<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// "Your year in Aura" and "Your month", told card by card over the whole app below the titlebar:
	// Aura for Android's stories (`AuraWrappedStories.kt`), a flat strong colour each with its figure in
	// giant type, and the songs of that card playing under it. Opened from the period's page.
	// Click the right side to go on and the left to go back, or use the arrow keys. Every card can be
	// saved or copied as a picture (`wrappedimage.ts`).
	//
	// PERFORMANCE (docs/UI-PERFORMANCE.md): nothing moves at rest. The entrances and the colour that
	// opens over the last card end by themselves, and reduced motion has none of them.
	import { onDestroy, onMount } from 'svelte';
	import { fade } from 'svelte/transition';
	import { cubicInOut } from 'svelte/easing';
	import { MediaQuery } from 'svelte/reactivity';
	import { beforeNavigate } from '$app/navigation';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		ArrowLeft01Icon,
		ArrowRight01Icon,
		Cancel01Icon,
		Copy01Icon,
		Image01Icon,
		MusicNote01Icon,
		PlayIcon,
		PlayListAddIcon,
		RepeatIcon,
		Tick02Icon,
		VolumeHighIcon,
		VolumeMute02Icon
	} from '@hugeicons/core-free-icons';
	import Giant from './Giant.svelte';
	import RecapConfetti from './RecapConfetti.svelte';
	import * as api from '$lib/api';
	import type { SongItem } from '$lib/api';
	import { coverMissed } from '$lib/cover';
	import { seen } from '$lib/hidden.svelte';
	import { currentLocale, t } from '$lib/i18n.svelte';
	import { openNewPlaylist, pageCover, playback, toast, ui } from '$lib/player.svelte';
	import { heatWeeks, lengthOf, longestRun, previewAt, SONG_DAYS_MIN } from '$lib/recap';
	import { typing } from '$lib/shortcuts';
	import { heat, tagOf } from '$lib/stats';
	import { thumb } from '$lib/thumb';
	import { windowCorners } from '$lib/win.svelte';
	import { cardsOf, rangeOf, soundsOf, type Story } from '$lib/wrapped';
	import { drawCard } from '$lib/wrappedimage';
	import { SWATCHES, swatch } from '$lib/wrappedlook';
	import { artistPhotos } from '$lib/wrappedphotos.svelte';
	import { imageName, runColumns, periodName, viewOf } from '$lib/wrappedview';

	let { story }: { story: Story } = $props();
	// Fixed for as long as this is up: closing clears `ui.wrappedStory` while it fades out.
	// svelte-ignore state_referenced_locally
	const { recap, period, genre, at: opensOn } = story;
	const [since, until] = rangeOf(period);

	const close = () => (ui.wrappedStory = null);
	// A link out (a dialog's, say) lands on a page this would only hide.
	beforeNavigate(close);

	const tag = $derived(tagOf(currentLocale.id));
	const photos = artistPhotos(() => [...recap.topArtists.slice(0, 5), recap.topNewArtist]);
	const cards = cardsOf(recap, period) ?? [];
	const views = $derived(cards.map((c) => viewOf(c, recap, period, tag, photos.faces, genre)));
	let index = $state(Math.max(0, cards.findIndex((c) => c.kind === opensOn)));
	const card = $derived(views[index]);
	const look = $derived(swatch(index));

	let view: HTMLElement;
	let [w, h] = $state([0, 0]);
	/** Little height: what a card can do without gives its room to the rest. */
	const short = $derived(h < 760);
	onMount(() => view.focus());

	// The page under this is out of rendering once it is covered (+layout), as under theater mode.
	// Mounted without a fade, there is no introend to wait for.
	$effect(() => {
		const frame = requestAnimationFrame(() => {
			if (!view.getAnimations().length) pageCover.recap = true;
		});
		return () => {
			cancelAnimationFrame(frame);
			pageCover.recap = false;
		};
	});

	/** Where the next card's colour opens from: the side moved toward. */
	let from = '100% 50%';
	function go(i: number) {
		const to = Math.max(0, Math.min(cards.length - 1, i));
		if (to === index) return;
		from = to > index ? '100% 50%' : '0% 50%';
		index = to;
	}
	// Captured, so it runs before the app's own arrows (seek) and marks the key handled. Not while a
	// dialog over this (new playlist) or a field has it.
	function onKey(e: KeyboardEvent) {
		if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey || typing(e.target)) return;
		const owner =
			e.target instanceof HTMLElement && e.target.closest('[role=dialog],[role=alertdialog],[role=menu]');
		if (owner && owner !== view) return;
		const step = { ArrowRight: 1, PageDown: 1, ArrowLeft: -1, PageUp: -1 }[e.key];
		if (step) go(index + step);
		else if (e.key === 'Escape') close();
		else return;
		e.preventDefault();
	}

	const reduced = new MediaQuery('prefers-reduced-motion: reduce');
	const wipe = (_: Element) => ({
		duration: reduced.current ? 0 : 600,
		easing: cubicInOut,
		css: (n: number) => `clip-path: circle(${(n * 150).toFixed(2)}% at ${from})`
	});
	/** The last card stays put underneath until the colour has covered it. */
	const hold = (_: Element) => ({
		duration: reduced.current ? 0 : 600,
		css: () => 'z-index: 0; pointer-events: none'
	});

	// --- What only one card shows ---------------------------------------------------------------
	let picked = $state<string | null>(null);
	const guess = cards.find((c) => c.kind === 'guess');

	const repeated = cards.find((c) => c.kind === 'repeated')?.song.song;
	let songDays = $state.raw<[string, number][]>([]);
	/** The most repeated song day by day, once it came back on enough days to make a habit. */
	const grid = $derived.by(() => {
		if (songDays.length < SONG_DAYS_MIN || !recap.days.length) return null;
		const to = new Date(Math.min(until * 1000 - 1, Date.now()));
		return {
			weeks: heatWeeks(songDays, new Date(`${recap.days[0][0]}T00:00`), to),
			most: Math.max(...songDays.map(([, n]) => n)),
			run: longestRun(songDays)
		};
	});
	const days = (n: number) =>
		new Intl.NumberFormat(tag, { style: 'unit', unit: 'day', unitDisplay: 'long' }).format(n);

	// --- Sound ----------------------------------------------------------------------------------
	// Each card plays its own song on a preview player (`preview.rs`): the queue, the stats, the
	// scrobbles and YouTube's history never see it. What was playing is paused for it and resumed after.
	let atHour = $state.raw<SongItem | undefined>();
	onMount(() => {
		if (repeated) api.recapSongDays(repeated.video_id, since, until).then((d) => (songDays = d), () => {});
		const peak = cards.find((c) => c.kind === 'hour')?.hour;
		if (peak === undefined) return;
		api
			.recapHourSongs(since, until, peak, (peak + 1) % 24)
			.then((s) => (atHour = seen(s.map((x) => x.song))[0]), () => {});
	});
	const sounds = $derived(soundsOf(cards, recap, atHour));
	let sound = $state(true);
	let sounding = $state.raw<SongItem | null>(null);
	/** Whether we paused the main player, so closing resumes it. */
	let pausedMain = false;
	/** Bumped by every start and stop: a start that has been overtaken does nothing more. */
	let ask = 0;
	async function startSong(song: SongItem) {
		const mine = ++ask;
		sounding = song;
		if (!pausedMain && playback.now && !playback.paused) {
			try {
				await api.togglePause();
				pausedMain = true;
			} catch {
				// The music we'd pause is still playing: don't play over it.
				if (mine === ask) sounding = null;
				return;
			}
		}
		if (mine !== ask) return;
		try {
			await api.previewPlay(
				song.video_id,
				!!song.is_upload,
				lengthOf(song.duration),
				previewAt(song.duration)
			);
		} catch (e) {
			console.warn('wrapped preview', e);
			// Nothing plays in its place, so give the paused music back.
			if (mine === ask) stopSound();
		}
	}
	function stopSound() {
		ask++;
		sounding = null;
		api.previewStop().catch(() => {});
		if (pausedMain) {
			pausedMain = false;
			api.togglePause().catch(() => {});
		}
	}
	// A beat after the card lands, so flicking through doesn't start a song per card.
	$effect(() => {
		const song = sounds[index];
		if (!sound || !song) return;
		const timer = setTimeout(() => {
			if (song.video_id !== sounding?.video_id) void startSong(song);
		}, 350);
		return () => clearTimeout(timer);
	});
	// Someone started the main player again (Space, a media key): their music wins.
	let wasPaused = playback.paused;
	$effect(() => {
		const paused = playback.paused;
		if (wasPaused && !paused && sounding) {
			ask++;
			pausedMain = false;
			sound = false;
			sounding = null;
			api.previewStop().catch(() => {});
		}
		wasPaused = paused;
	});
	function toggleSound() {
		sound = !sound;
		if (!sound) stopSound();
	}
	// Starts at the app's own level; moving it changes only this player's.
	let volume = $state(Math.round(playback.volume));
	function setVolume(v: number) {
		volume = v;
		api.previewVolume(v).catch(() => {});
	}
	onDestroy(stopSound);

	// --- The picture ----------------------------------------------------------------------------
	let busy = $state(false);
	const picture = () => drawCard(card, look);
	async function share(how: 'save' | 'copy') {
		busy = true;
		try {
			const bytes = new Uint8Array(await (await picture()).arrayBuffer());
			if (how === 'copy') {
				await api.copyRecapCard(bytes);
				toast.success(t('wrapped.image_copied'));
			} else if (await api.saveRecapCard(bytes, imageName(period, index))) {
				toast.success(t('wrapped.image_saved'));
			}
		} catch {
			toast.error(t('wrapped.image_failed'));
		} finally {
			busy = false;
		}
	}
	/** The last card shows the very picture it saves. */
	let poster = $state<string | null>(null);
	$effect(() => {
		if (card?.kind !== 'final') return;
		let url: string | null = null;
		let gone = false;
		drawCard(card, look).then(
			(png) => {
				if (gone) return;
				poster = url = URL.createObjectURL(png);
			},
			() => {}
		);
		return () => {
			gone = true;
			if (url) URL.revokeObjectURL(url);
		};
	});

	const songs = recap.topSongs.map((s) => s.song);
	const listName = $derived(t('wrapped.list_title', { period: periodName(period, tag) }));
	const BTN =
		'pointer-events-auto inline-flex h-11 cursor-pointer items-center gap-2 whitespace-nowrap rounded-full px-5 text-sm font-extrabold transition-transform hover:scale-[1.03] active:scale-[0.98] disabled:pointer-events-none disabled:opacity-50';
	/** What the outline behind a card repeats. */
	const echo = $derived(card?.list?.[0]?.title ?? card?.big ?? card?.kicker ?? '');
</script>

{#snippet pic(url: string | null | undefined, px: number, cls = '')}
	{#if url}
		<img
			src={thumb(url, px)}
			alt=""
			draggable="false"
			class="h-full w-full object-cover {cls}"
			onerror={coverMissed}
		/>
	{:else}
		<span class="grid h-full w-full place-items-center bg-(--ink)/10">
			<HugeiconsIcon icon={MusicNote01Icon} class="size-1/3 opacity-50" />
		</span>
	{/if}
{/snippet}

<!-- Tilted on a hard shadow, framed in ink. -->
{#snippet framed(url: string | null | undefined, tilt: number, size: string)}
	<div
		class="slap aspect-square shrink-0 overflow-hidden border-[6px] border-(--ink) shadow-[16px_16px_0_var(--shadow)] {size}"
		style="rotate:{tilt}deg"
	>
		{@render pic(url, 800, card.round ? 'object-[center_25%]' : '')}
	</div>
{/snippet}

{#snippet bars(tall: string)}
	<div class="flex w-full items-end {card.bars!.length > 12 ? 'gap-1' : 'gap-2.5'}" aria-hidden="true">
		{#each card.bars! as b, i (i)}
			<div class="min-w-0 flex-1 text-center">
				<div class="flex items-end {tall}">
					<div
						class="grow w-full rounded-t-md {b.top ? 'bg-(--pop)' : 'bg-(--ink)/30'}"
						style="height:{Math.max(1.5, b.at * 100)}%;--d:{i / 3}"
					></div>
				</div>
				<div class="mt-2 h-5 whitespace-nowrap text-sm font-extrabold {b.top ? '' : 'opacity-70'}">{b.label}</div>
			</div>
		{/each}
	</div>
{/snippet}

{#snippet words(max: number, lines = 2)}
	<div class="min-w-0">
		<h2 class="rise text-base font-extrabold uppercase tracking-[0.14em]! @5xl:text-lg">{card.kicker}</h2>
		{#if card.big}
			<div class="rise mt-4 text-(--pop)" style="--d:1">
				<Giant text={card.big.toLocaleUpperCase(tag)} {max} {lines} />
			</div>
		{/if}
		{#each card.lines as line, i (i)}
			<p class="rise mt-4 max-w-2xl text-xl font-bold leading-snug @5xl:text-2xl" style="--d:{2 + i}">{line}</p>
		{/each}
	</div>
{/snippet}

<svelte:window onkeydowncapture={onKey} />

<!-- z-40: under dialogs and toasts, so the new-playlist dialog and the save toast land on top. -->
<div
	bind:this={view}
	bind:clientWidth={w}
	bind:clientHeight={h}
	transition:fade={{ duration: 220 }}
	onintroend={() => (pageCover.recap = true)}
	onoutrostart={() => (pageCover.recap = false)}
	class="story fixed inset-x-0 bottom-0 top-9 z-40 overflow-hidden outline-none {windowCorners()
		? 'rounded-b-[12px]'
		: ''}"
	style="background:{look.ground};color:{look.ink}"
	tabindex="-1"
	role="dialog"
	aria-modal="true"
	aria-label={periodName(period, tag)}
>
	{#key index}
		<section
			in:wipe
			out:hold
			class="@container absolute inset-0 z-[1] overflow-y-auto overflow-x-hidden"
			style="--ground:{look.ground};--ink:{look.ink};--pop:{look.pop};--shadow:{look.ink === '#ffffff'
				? '#111'
				: look.ink};color:{look.ink};background:{look.ground}"
		>
			<div class="relative isolate flex min-h-full flex-col justify-center overflow-hidden px-[max(5rem,8cqw)] pb-24 pt-20">
				<div
					class="echo pointer-events-none absolute -left-20 -top-16 -z-10 w-[200%] rotate-[-8deg] whitespace-nowrap"
					aria-hidden="true"
				>
					{#each { length: 8 } as _, i (i)}<div>{`${echo} `.repeat(6)}</div>{/each}
				</div>
				<!-- Two buttons under the card, a third and two thirds wide, so a click anywhere turns it. The
				     arrows are the same two for a keyboard or a screen reader. -->
				{#each [-1, 1] as step (step)}
					<button
						class="absolute inset-y-0 cursor-pointer {step < 0 ? 'left-0 w-1/3' : 'right-0 w-2/3'}"
						tabindex="-1"
						aria-hidden="true"
						onclick={() => go(index + step)}
					></button>
				{/each}
				<div class="pointer-events-none relative mx-auto w-full max-w-[100rem]" aria-live="polite">
					{#if card.kind === 'intro'}
						{@const n = card.covers!.length >= 9 ? 9 : card.covers!.length >= 4 ? 4 : 1}
						<div class="grid items-center gap-[5cqw] @3xl:grid-cols-[1.1fr_1fr]">
							<div>
								{@render words(Math.min(w * 0.24, h * 0.5))}
								<p class="rise mt-5 text-2xl font-extrabold" style="--d:2">
									{t(period.month === undefined ? 'wrapped.hero_year' : 'wrapped.hero_month')}
								</p>
								<p class="rise mt-3 text-base font-semibold opacity-85" style="--d:3">{card.hint}</p>
							</div>
							<div
								class="mx-auto grid rotate-6 gap-3 {n === 9
									? 'w-[min(38cqw,60vh)] grid-cols-3'
									: n === 4
										? 'w-[min(36cqw,54vh)] grid-cols-2'
										: 'w-[min(34cqw,48vh)]'}"
							>
								{#each card.covers!.slice(0, n) as c, i (i)}
									<div class="slap aspect-square overflow-hidden border-4 border-(--ink) shadow-[8px_8px_0_var(--shadow)]" style="--d:{i / 2}">
										{@render pic(c, n === 1 ? 800 : 400)}
									</div>
								{/each}
							</div>
						</div>
					{:else if card.kind === 'guess' && guess?.kind === 'guess'}
						<h2 class="rise text-center text-lg font-extrabold uppercase tracking-[0.14em]!">{card.kicker}</h2>
						<div class="rise mt-4 text-center text-(--pop)" style="--d:1">
							<Giant text={card.big!} max={Math.min(84, h * 0.1)} />
						</div>
						<div class="mx-auto mt-10 grid grid-cols-3 gap-[3cqw]" style="width:min(100%,{h * 1.05}px)">
							{#each guess.songs as song, i (song.video_id)}
								{@const right = song.video_id === guess.answer}
								<button
									class="slap pointer-events-auto min-w-0 cursor-pointer text-left transition-opacity disabled:cursor-default {picked &&
									!right
										? 'opacity-40'
										: ''}"
									style="--d:{2 + i};rotate:{[-3, 1.5, 3][i]}deg"
									disabled={picked !== null}
									onclick={() => (picked = song.video_id)}
								>
									<span
										class="relative block aspect-square border-[6px] shadow-[12px_12px_0_var(--shadow)] {picked && right
											? 'border-(--pop)'
											: 'border-(--ink)'}"
									>
										{@render pic(song.thumbnail, 400)}
										{#if picked && right}
											<span class="absolute -right-5 -top-5 grid size-14 place-items-center rounded-full bg-(--pop) text-(--ground)">
												<HugeiconsIcon icon={Tick02Icon} class="size-8" />
											</span>
										{/if}
									</span>
									<span class="mt-6 block text-xl font-extrabold [overflow-wrap:anywhere]" {@attach fitName(song.title)}>{song.title}</span>
									<span class="block truncate font-semibold opacity-80">{song.artists}</span>
								</button>
							{/each}
						</div>
						<div class="mt-6 flex min-h-12 flex-wrap items-center justify-center gap-5" aria-live="polite">
							{#if picked}
								<p class="text-2xl font-black">
									{picked === guess.answer ? t('recap.guess_right') : t('recap.guess_wrong')}
								</p>
								<button class="{BTN} bg-(--ink) text-(--ground)" onclick={() => go(index + 1)}>
									{t('recap.guess_reveal')}
									<HugeiconsIcon icon={ArrowRight01Icon} class="size-5" />
								</button>
							{/if}
						</div>
					{:else if card.kind === 'artists' && card.list}
						{@const [top, ...rest] = card.list}
						<div class="grid items-center gap-[5cqw] @3xl:grid-cols-[1.25fr_1fr]">
							<div class="min-w-0">
								<h2 class="rise text-base font-extrabold uppercase tracking-[0.14em]! @5xl:text-lg">{card.kicker}</h2>
								<div class="rise mt-4 text-(--pop)" style="--d:1">
									<Giant text={top.title.toLocaleUpperCase(tag)} max={Math.min(w * 0.17, h * 0.26)} lines={2} />
								</div>
								<span class="rise mt-6 inline-block bg-(--ink) px-5 py-2.5 text-xl font-black text-(--ground)" style="--d:2">
									{t('wrapped.rank_one')} · {top.detail}
								</span>
							</div>
							<div class="mx-auto">{@render framed(top.cover, 5, 'w-[min(30cqw,42vh)]')}</div>
						</div>
						{#if rest.length}
							<ol class="mt-[5vh] grid gap-x-12 {rest.length > 1 ? '@3xl:grid-cols-2' : ''}">
								{#each rest as a, i (i)}
									<li class="rise flex items-center gap-5 border-t-4 border-(--ink) py-2.5" style="--d:{3 + i}">
										<b class="w-9 text-4xl font-black tabular-nums">{i + 2}</b>
										<span class="size-13 shrink-0 overflow-hidden rounded-full">{@render pic(a.cover, 120)}</span>
										<b class="min-w-0 flex-1 text-xl font-extrabold @5xl:text-2xl [overflow-wrap:anywhere]" {@attach fitName(a.title)}>{a.title}</b>
										<b class="whitespace-nowrap text-lg">{a.detail}</b>
									</li>
								{/each}
							</ol>
						{/if}
					{:else if card.kind === 'songs' && card.list}
						<div class="grid items-center gap-[4cqw] @3xl:grid-cols-[auto_minmax(0,1fr)]">
							<div class="mx-auto">{@render framed(card.list[0].cover, -5, 'w-[min(30cqw,52vh)]')}</div>
							<div class="min-w-0">
								<h2 class="rise text-base font-extrabold uppercase tracking-[0.14em]! @5xl:text-lg">{card.kicker}</h2>
								<ol class="mt-5">
									{#each card.list as s, i (i)}
										<li class="rise py-[1vh]" style="--d:{1 + i}">
											<div class="flex items-center gap-5">
												<b class="w-12 shrink-0 text-center text-5xl font-black tabular-nums {i ? '' : 'text-(--pop)'}">{i + 1}</b>
												{#if i}<span class="size-12 shrink-0 overflow-hidden">{@render pic(s.cover, 120)}</span>{/if}
												<span class="min-w-0 flex-1">
													<b class="block font-black leading-tight {i ? 'text-xl' : 'text-4xl'} [overflow-wrap:anywhere]" {@attach fitName(s.title)}>{s.title}</b>
													<span class="block truncate font-semibold opacity-80">{s.detail}</span>
												</span>
											</div>
											<div class="widen mt-2 h-1.5 {i ? 'bg-(--ink)' : 'bg-(--pop)'}" style="width:{(s.share ?? 0) * 100}%;--d:{2 + i}"></div>
										</li>
									{/each}
								</ol>
							</div>
						</div>
					{:else if card.kind === 'albums' && card.list}
						{@const [top, ...rest] = card.list}
						<div class="grid items-center gap-[5cqw] @3xl:grid-cols-[auto_minmax(0,1fr)]">
							<div class="mx-auto">{@render framed(top.cover, -4, 'w-[min(34cqw,58vh)]')}</div>
							<div class="min-w-0">
								<h2 class="rise text-base font-extrabold uppercase tracking-[0.14em]! @5xl:text-lg">{card.kicker}</h2>
								<div class="rise mt-4 text-(--pop)" style="--d:1">
									<Giant text={top.title.toLocaleUpperCase(tag)} max={Math.min(w * 0.1, h * 0.17)} lines={3} />
								</div>
								<p class="rise mt-3 text-xl font-bold" style="--d:2">{top.detail}</p>
								{#if rest.length}
									<ol class="mt-[4vh] grid grid-cols-4 gap-5">
										{#each rest as a, i (i)}
											<li class="slap min-w-0" style="--d:{3 + i}">
												<div class="aspect-square overflow-hidden border-4 border-(--ink)">{@render pic(a.cover, 400)}</div>
												<b class="mt-2 block font-extrabold [overflow-wrap:anywhere]" {@attach fitName(`${i + 2}. ${a.title}`)}>{i + 2}. {a.title}</b>
											</li>
										{/each}
									</ol>
								{/if}
							</div>
						</div>
					{:else if card.kind === 'minutes' && card.stats && card.bars}
						{@render words(Math.min(w * 0.17, h * 0.3), 1)}
						<div class="mt-[5vh] grid items-end gap-[5cqw] @3xl:grid-cols-[1fr_1.3fr]">
							<dl class="grid grid-cols-2 gap-x-10">
								{#each card.stats as s, i (s.label)}
									<div class="rise flex flex-col-reverse border-t-4 border-(--ink) py-3" style="--d:{3 + i}">
										<dt class="font-bold opacity-85">{s.label}</dt>
										<dd class="text-5xl font-black tracking-[-0.04em] tabular-nums">{s.value}</dd>
									</div>
								{/each}
							</dl>
							{@render bars('h-[24vh]')}
						</div>
					{:else if (card.kind === 'weekday' || card.kind === 'hour') && card.bars}
						{@render words(Math.min(w * 0.16, h * 0.28), 1)}
						<div class="mt-[6vh]">{@render bars('h-[30vh]')}</div>
					{:else if card.kind === 'sources' && card.bars}
						{@render words(Math.min(w * 0.24, h * 0.4), 1)}
						<div class="mt-[6vh] flex h-[12vh] gap-2">
							{#each card.bars as b, i (i)}
								<div class="widen {b.top ? 'bg-(--pop)' : i === 1 ? 'bg-(--ink)' : 'bg-(--ink)/40'}" style="width:{b.at * 100}%;--d:{2 + i}"></div>
							{/each}
						</div>
						<div class="mt-4 flex flex-wrap gap-x-10 gap-y-2 text-xl font-extrabold">
							{#each card.bars as b, i (i)}
								<span class="flex items-center gap-3">
									<i class="size-5 {b.top ? 'bg-(--pop)' : i === 1 ? 'bg-(--ink)' : 'bg-(--ink)/40'}"></i>{b.label}
								</span>
							{/each}
						</div>
					{:else if card.kind === 'streak' && card.run}
						{@const shown = Math.min(card.run, 84)}
						<div class="grid items-center gap-[5cqw] @3xl:grid-cols-2">
							{@render words(Math.min(w * 0.13, h * 0.26))}
							<div
								class="mx-auto grid w-[min(36cqw,56vh)] gap-2"
								style="grid-template-columns:repeat({runColumns(card.run)},minmax(0,1fr))"
								aria-hidden="true"
							>
								{#each { length: shown } as _, i (i)}
									<span class="slap grid aspect-square place-items-center rounded-md bg-(--pop) text-(--ground)" style="--d:{Math.min(i / 4, 10)}">
										<HugeiconsIcon icon={Tick02Icon} class="size-3/5" strokeWidth={3} />
									</span>
								{/each}
							</div>
						</div>
					{:else if card.kind === 'final' && card.rows}
						<div class="grid items-center gap-[6cqw] @3xl:grid-cols-[auto_minmax(0,1fr)]">
							<div class="slap mx-auto aspect-[9/16] h-[min(68vh,50rem)] rotate-[-2deg] overflow-hidden rounded-xl bg-(--ink)/10 shadow-2xl">
								{#if poster}<img src={poster} alt="" draggable="false" class="h-full w-full" />{/if}
							</div>
							<div class="min-w-0">
								<h2 class="rise text-lg font-extrabold uppercase tracking-[0.14em]!">{card.kicker} · {card.big}</h2>
								<dl class="mt-5 {short ? 'grid grid-cols-2 gap-x-6' : ''}">
									{#each card.rows as r, i (r.label)}
										<div class="rise border-t-4 border-(--ink) py-[1.1vh]" style="--d:{1 + i}">
											<dt class="font-bold opacity-85">{r.label}</dt>
											<dd class="text-(--pop)"><Giant text={r.value} max={Math.min(58, h * 0.07)} lines={1} /></dd>
										</div>
									{/each}
								</dl>
								<div class="rise mt-4 flex flex-wrap gap-3" style="--d:6">
									<button class="{BTN} bg-(--pop) text-(--ground)" onclick={() => (close(), api.playPlaylist(songs, 0, undefined, listName))}>
										<HugeiconsIcon icon={PlayIcon} class="size-5" />{t('common.play_all')}
									</button>
									<button class="{BTN} border-2 border-current" onclick={() => openNewPlaylist(songs, listName)}>
										<HugeiconsIcon icon={PlayListAddIcon} class="size-5" />{t('wrapped.list_save')}
									</button>
									<button class="{BTN} border-2 border-current" onclick={() => ((picked = null), go(0))}>
										<HugeiconsIcon icon={RepeatIcon} class="size-5" />{t('recap.again')}
									</button>
								</div>
								{#if !short}<p class="mt-4 text-sm font-semibold opacity-75">{t('wrapped.share_note')}</p>{/if}
							</div>
						</div>
						<RecapConfetti colors={SWATCHES.map((s) => s.ground)} />
					{:else}
						<!-- One fact and its picture: a photo, a ring, a leaf of the calendar or an emblem. -->
						<div class="grid items-center gap-[5cqw] @3xl:grid-cols-[1.25fr_1fr]">
							<div class="min-w-0">
								{@render words(Math.min(w * 0.15, h * 0.25), 3)}
								{#if card.kind === 'repeated' && grid && !short}
									{@const cols = `repeat(${grid.weeks.length},minmax(0,1fr))`}
									<div class="rise mt-[4vh]" style="--d:4">
										<p class="text-sm font-extrabold uppercase tracking-[0.14em]">{t('recap.song_grid')}</p>
										<!-- 22px a week at most, so a short history doesn't blow up into big squares. -->
										<div class="mt-3 max-w-full" style="width:{grid.weeks.length * 22}px" aria-hidden="true">
											<div class="grid gap-x-[3px] text-xs font-bold" style="grid-template-columns:{cols}">
												{#each grid.weeks as week, i (i)}
													<span class="h-4 whitespace-nowrap">
														{week.month ? new Intl.DateTimeFormat(tag, { month: 'short' }).format(week.month) : ''}
													</span>
												{/each}
											</div>
											<div class="mt-1 grid grid-flow-col gap-[3px]" style="grid-template-rows:repeat(7,auto);grid-auto-columns:minmax(0,1fr)">
												{#each grid.weeks as week, i (i)}
													{#each week.days as n, d (d)}
														<span
															class="aspect-square rounded-[3px]"
															style={n === null
																? undefined
																: `background:color-mix(in srgb, var(--pop) ${[0, 45, 65, 85, 100][heat(n, grid.most)]}%, color-mix(in srgb, var(--ink) 18%, var(--ground)))`}
														></span>
													{/each}
												{/each}
											</div>
										</div>
										<p class="mt-3 flex flex-wrap gap-x-4 font-bold">
											<span>{t('recap.song_days', { days: days(songDays.length) })}</span>
											{#if grid.run > 1}<span class="opacity-80">{t('recap.song_streak', { days: days(grid.run) })}</span>{/if}
										</p>
									</div>
								{/if}
							</div>
							<div class="mx-auto">
								{#if card.ring !== undefined}
									<div
										class="slap grid aspect-square w-[min(34cqw,56vh)] place-items-center rounded-full"
										style="background:conic-gradient(var(--pop) {card.ring}turn, color-mix(in srgb, var(--ink) 22%, transparent) 0)"
									>
										<div class="aspect-square w-[78%] overflow-hidden rounded-full border-[6px] border-(--ground)">
											{@render pic(card.cover, 800, 'object-[center_25%]')}
										</div>
									</div>
								{:else if card.leaf}
									<div class="slap w-[min(30cqw,46vh)] rotate-3 border-[6px] border-(--ink) bg-(--ink) text-center text-(--ground) shadow-[16px_16px_0_var(--pop)]">
										<div class="py-3 text-2xl font-black uppercase">{card.leaf.month}</div>
										<div class="bg-(--ground) pb-8 pt-4 text-(--ink)">
											<div class="font-black leading-none tracking-[-0.06em]" style="font-size:min(17cqw,26vh)">{card.leaf.day}</div>
											<div class="mt-2 text-2xl font-extrabold capitalize">{card.leaf.weekday}</div>
										</div>
									</div>
								{:else if card.icon}
									<div class="slap grid aspect-square w-[min(32cqw,52vh)] rotate-6 place-items-center rounded-[22%] bg-(--ink) text-(--ground)">
										<HugeiconsIcon icon={card.icon} class="size-3/5" strokeWidth={1.6} />
									</div>
								{:else}
									{@render framed(card.cover, 5, 'w-[min(32cqw,50vh)]')}
								{/if}
							</div>
						</div>
					{/if}
				</div>
			</div>
		</section>
		{#if card.kind === 'guess' && guess?.kind === 'guess' && picked === guess.answer}
			<RecapConfetti colors={SWATCHES.map((s) => s.ground)} />
		{/if}
	{/key}

	<!-- In the card's ink, over it in every state. -->
	<header class="absolute inset-x-0 top-0 z-20 flex h-14 items-center gap-4 px-5" style="color:{look.ink}">
		<nav class="flex min-w-0 flex-1 gap-1.5">
			{#each cards as _, i (i)}
				<button
					class="group flex-1 cursor-pointer py-3"
					aria-label={t('recap.go_to', { n: i + 1 })}
					aria-current={i === index ? 'step' : undefined}
					onclick={() => go(i)}
				>
					<span class="block h-1.5 rounded-full {i <= index ? 'bg-current' : 'bg-current/25 group-hover:bg-current/45'}"></span>
				</button>
			{/each}
		</nav>
		<!-- The level shows while the pointer is over the speaker or the slider has focus; its room is
		     always kept, so the speaker never moves. -->
		<div class="group/vol flex shrink-0 items-center gap-1">
			<input
				type="range"
				class="range w-24 opacity-0 transition-opacity group-hover/vol:shown group-focus-within/vol:shown"
				style="--pct:{volume}%;--primary:{look.ink};--muted:color-mix(in oklab, {look.ink} 25%, transparent)"
				min="0"
				max="100"
				value={volume}
				oninput={(e) => setVolume(Number(e.currentTarget.value))}
				aria-label={t('recap.volume')}
			/>
			<button
				onclick={toggleSound}
				class="grid size-10 shrink-0 cursor-pointer place-items-center rounded-full transition-colors hover:bg-current/15"
				title={sound ? t('recap.sound_off') : t('recap.sound_on')}
				aria-label={sound ? t('recap.sound_off') : t('recap.sound_on')}
				aria-pressed={sound}
			>
				<!-- altIcon/showAlt, not a ternary: `icon` is read once at mount. -->
				<HugeiconsIcon icon={VolumeHighIcon} altIcon={VolumeMute02Icon} showAlt={!sound} class="size-5" />
			</button>
		</div>
		<button
			onclick={close}
			class="grid size-10 shrink-0 cursor-pointer place-items-center rounded-full transition-colors hover:bg-current/15"
			title="{t('recap.close')} (Esc)"
			aria-label={t('recap.close')}
		>
			<HugeiconsIcon icon={Cancel01Icon} class="size-5" />
		</button>
	</header>

	{#each [-1, 1] as step (step)}
		<button
			class="absolute top-1/2 z-20 grid size-12 -translate-y-1/2 cursor-pointer place-items-center rounded-full bg-current/10 transition-colors hover:bg-current/20 {step <
			0
				? 'left-4'
				: 'right-4'} {cards[index + step] ? '' : 'invisible'}"
			style="color:{look.ink}"
			aria-label={step < 0 ? t('wrapped.previous') : t('wrapped.next')}
			onclick={() => go(index + step)}
		>
			<HugeiconsIcon icon={step < 0 ? ArrowLeft01Icon : ArrowRight01Icon} class="size-6" />
		</button>
	{/each}

	<footer class="pointer-events-none absolute inset-x-0 bottom-0 z-20 grid h-20 grid-cols-[1fr_auto_1fr] items-center gap-6 px-6" style="color:{look.ink}">
		<span class="sr-only" aria-live="polite">{t('wrapped.progress', { n: index + 1, total: cards.length })}</span>
		<p class="col-start-2 flex min-w-0 items-center gap-2 font-bold">
			{#if sounding && card.kind !== 'guess'}
				<HugeiconsIcon icon={MusicNote01Icon} class="size-5 shrink-0" />
				<span class="truncate">{sounding.title} · {sounding.artists}</span>
			{/if}
		</p>
		{#if card.kind !== 'guess'}
			<div class="flex justify-end gap-2">
				<button class="{BTN} border-2 border-current" disabled={busy} onclick={() => share('copy')}>
					<HugeiconsIcon icon={Copy01Icon} class="size-4.5" />{t('wrapped.copy_image')}
				</button>
				<button class={BTN} style="background:{look.ink};color:{look.ground}" disabled={busy} onclick={() => share('save')}>
					<HugeiconsIcon icon={Image01Icon} class="size-4.5" />{t('wrapped.save_image')}
				</button>
			</div>
		{/if}
	</footer>
</div>

<style>
	/* The story's own type: a poster face, whatever the theme sets. */
	.story {
		font-family: 'Inter Variable', sans-serif;
	}
	.echo {
		font-size: 11rem;
		font-weight: 900;
		line-height: 1;
		letter-spacing: -0.05em;
		color: transparent;
		-webkit-text-stroke: 2px var(--ink);
		opacity: 0.13;
	}
	/* Entrances, each once. `translate` and `scale` are their own properties, so a piece keeps its
	   resting tilt. `--d` is the order the pieces arrive in. */
	.story :global(:is(.rise, .slap, .grow, .widen)) {
		animation-duration: 600ms;
		animation-timing-function: cubic-bezier(0.2, 0.8, 0.2, 1);
		animation-fill-mode: both;
		animation-delay: calc(var(--d, 0) * 80ms);
	}
	.story :global(.rise) {
		animation-name: story-rise;
	}
	.story :global(.slap) {
		animation-name: story-slap;
	}
	.story :global(.grow) {
		animation-name: story-grow;
		transform-origin: bottom;
	}
	.story :global(.widen) {
		animation-name: story-widen;
		transform-origin: left;
	}
	@keyframes -global-story-rise {
		from {
			opacity: 0;
			translate: 0 28px;
		}
	}
	@keyframes -global-story-slap {
		from {
			opacity: 0;
			scale: 1.25;
		}
	}
	@keyframes -global-story-grow {
		from {
			scale: 1 0;
		}
	}
	@keyframes -global-story-widen {
		from {
			scale: 0 1;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.story :global(:is(.rise, .slap, .grow, .widen)) {
			animation: none;
		}
	}
</style>
