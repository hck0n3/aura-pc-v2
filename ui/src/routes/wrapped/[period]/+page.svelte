<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// "Your year in Aura" (/wrapped/2026) and "Your month" (/wrapped/2026-12), after Android's hub
	// (`AuraWrappedScreen.kt`): the number one artist's photo with the way into the story, the figures as
	// tiles that open it at their card, and under them the period's songs, artists and records. All of
	// it is counted on this computer.
	import { page } from '$app/state';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { PlayIcon, Playlist02Icon, Search01Icon } from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import { Skeleton } from '$lib/components/ui/skeleton';
	import ErrorState from '$lib/components/ErrorState.svelte';
	import SectionHeading from '$lib/components/SectionHeading.svelte';
	import Shelves from '$lib/components/Shelves.svelte';
	import TrackRow from '$lib/components/TrackRow.svelte';
	import * as api from '$lib/api';
	import type { BrowseItem } from '$lib/api';
	import { coverMissed } from '$lib/cover';
	import { recapWithoutHidden } from '$lib/hidden.svelte';
	import { currentLocale, t } from '$lib/i18n.svelte';
	import { openAddToPlaylist, openNewPlaylist, openPlayer, playback, ui } from '$lib/player.svelte';
	import { genreLabel } from '$lib/songfacts.svelte';
	import { listened, tagOf } from '$lib/stats';
	import { thumb, wideThumb } from '$lib/thumb';
	import {
		hasEnough,
		MIN_MINUTES,
		MIN_PLAYS,
		parsePeriod,
		personality,
		rangeBefore,
		rangeOf,
		topGenre,
		yearNow,
		type Card,
		type Period
	} from '$lib/wrapped';
	import { artistPhotos } from '$lib/wrappedphotos.svelte';
	import { EMBLEMS, minuteBars, periodName, periodTitle } from '$lib/wrappedview';

	const period = $derived(parsePeriod(page.params.period ?? '') ?? yearNow());
	const tag = $derived(tagOf(currentLocale.id));
	let counted = $state.raw<api.Recap | null>(null);
	const recap = $derived(counted && recapWithoutHidden(counted));
	let error = $state<string | null>(null);

	async function load(p: Period) {
		counted = null;
		error = null;
		try {
			const r = await api.wrapped(...rangeOf(p), rangeBefore(p));
			if (p === period) counted = r;
		} catch (e) {
			if (p === period) error = String(e);
		}
	}
	$effect(() => {
		load(period);
	});

	const photos = artistPhotos(() => [...(recap?.topArtists ?? []), recap?.topNewArtist]);
	let genres = $state.raw<Record<string, string>>({});
	$effect(() => {
		const names = recap?.topArtists.map((a) => a.name) ?? [];
		if (names.length) api.artistGenres(names).then((g) => (genres = g), () => {});
	});

	const enough = $derived(!!recap && hasEnough(recap));
	const num = $derived(new Intl.NumberFormat(tag));
	const minutes = $derived(Math.floor((recap?.secs ?? 0) / 60));
	const artist = $derived(recap?.topArtists[0]);
	const song = $derived(recap?.topSongs[0]?.song);
	const album = $derived(recap?.topAlbums[0]);
	const genre = $derived(recap ? genreLabel(topGenre(recap.topArtists, genres)) : '');
	const who = $derived(recap && enough ? personality(recap) : null);
	const bars = $derived(recap ? minuteBars(recap, period, tag) : []);
	const faceOf = (a: api.TopArtist) => (a.id && photos.faces[a.id]) || a.thumbnail;
	const wide = $derived(artist?.id ? photos.wide[artist.id] : undefined);
	/** With no photo of the artist's, the cover their music is known by. */
	const square = $derived((artist && faceOf(artist)) ?? song?.thumbnail);

	/** A full collage: with few covers the same ones go round, each row starting at another. */
	const collage = $derived.by(() => {
		const all = [...new Set(recap?.topSongs.flatMap((s) => s.song.thumbnail ?? []))].slice(0, 9);
		if (all.length === 9) return all;
		return all.length < 3 ? [] : Array.from({ length: 9 }, (_, i) => all[(i + Math.floor(i / 3)) % all.length]);
	});

	const songs = $derived(recap?.topSongs.map((s) => s.song) ?? []);
	const name = $derived(periodName(period, tag));
	const listTitle = $derived(t('wrapped.list_title', { period: name }));
	const shelves = $derived.by(() => {
		const artists: BrowseItem[] = (recap?.topArtists ?? []).flatMap((a) =>
			a.id
				? { kind: 'artist', id: a.id, title: a.name, subtitle: listened(a.secs, tag), thumbnail: faceOf(a) ?? undefined }
				: []
		);
		const albums: BrowseItem[] = (recap?.topAlbums ?? []).map((a) => ({
			kind: 'album',
			id: a.id,
			title: a.title,
			subtitle: a.artist,
			thumbnail: a.thumbnail ?? undefined
		}));
		return [
			{ title: t('wrapped.your_artists'), items: artists },
			{ title: t('wrapped.your_albums'), items: albums }
		].filter((s) => s.items.length);
	});

	function open(at?: Card['kind']) {
		if (recap) ui.wrappedStory = { recap, period, genre, at };
	}
	function play(i: number | null) {
		openPlayer();
		api.playPlaylist(songs, i, undefined, listTitle, false);
	}
	/** Songs that don't fill a list of their own. */
	const FEW = 5;
	const kicker = 'text-xs font-extrabold uppercase tracking-[0.13em]';
	const tile =
		'group/tile relative isolate min-w-0 cursor-pointer overflow-hidden rounded-3xl p-5 text-left text-white transition-transform hover:scale-[1.015]';
</script>

{#snippet photoTile(label: string, title: string, url: string | null | undefined, at: Card['kind'], detail = '')}
	<button class="{tile} flex flex-col justify-end bg-muted" onclick={() => open(at)}>
		{#if url}
			<img
				src={thumb(url, 544)}
				alt=""
				draggable="false"
				class="absolute inset-0 -z-10 h-full w-full object-cover object-[center_30%] transition-transform duration-500 group-hover/tile:scale-105"
				onerror={coverMissed}
			/>
		{/if}
		<span class="absolute inset-0 -z-10 bg-gradient-to-t from-black/85 via-black/25 to-transparent"></span>
		<span class={kicker}>{label}</span>
		<span
			class="mt-1 block font-heading font-black leading-tight tracking-tight [overflow-wrap:anywhere] {detail ? 'text-3xl' : 'text-xl'}"
			{@attach fitName(title, 2)}>{title}</span
		>
		{#if detail}<span class="mt-1 font-semibold text-white/90">{detail}</span>{/if}
	</button>
{/snippet}

<div class="page-hero @container relative isolate overflow-hidden p-6 [--pad:1.5rem]">
	{#if recap?.plays}
		<div class="content-in absolute inset-0 -z-10">
			{#if wide}
				<img src={wideThumb(wide, 1600)} alt="" class="h-[34rem] w-full object-cover object-[center_25%]" onerror={coverMissed} />
			{:else if square}
				<!-- A square picture at this width would be a close-up: it keeps its size, over itself blurred. -->
				<img src={thumb(square, 226)} alt="" class="h-[34rem] w-full scale-110 object-cover opacity-60 blur-2xl" />
				<div class="absolute inset-x-0 top-0 mx-auto h-[34rem] w-[34rem] [mask-image:linear-gradient(90deg,transparent,#000_25%,#000_75%,transparent)]">
					<img src={thumb(square, 800)} alt="" class="h-full w-full object-cover" onerror={coverMissed} />
				</div>
			{/if}
			<div class="absolute inset-0 bg-gradient-to-r from-background via-background/45 to-transparent"></div>
			<div class="absolute inset-0 top-0 h-[34rem] bg-gradient-to-b from-background/50 via-transparent via-40% to-background"></div>
			<div class="absolute inset-x-0 bottom-0 top-[34rem] bg-background"></div>
		</div>
	{:else}
		<div class="absolute inset-0 -z-10" style="background:linear-gradient(120deg, #8a3b12, #d9480f 40%, #b3125a 75%, #3b2a7a)"></div>
		<div class="absolute inset-x-0 bottom-0 -z-10 h-32 bg-gradient-to-t from-background to-transparent"></div>
	{/if}

	<div class="flex min-h-[25rem] items-center justify-between gap-10">
		<div class="min-w-0">
			<p class={kicker}>{periodTitle(period)}</p>
			<h1
				class="w-fit bg-[linear-gradient(90deg,#ffb347_20%,#ff3d7f_70%,#b98bff)] bg-clip-text pb-2 pr-3 font-black leading-none tracking-[-0.055em] text-transparent {period.month ===
				undefined
					? 'text-[8rem] @4xl:text-[10rem]'
					: 'text-6xl first-letter:uppercase @4xl:text-8xl'}"
			>
				{name}
			</h1>
			{#if enough}
				<p class="mt-2 text-xl font-bold">
					{t(period.month === undefined ? 'wrapped.hero_year' : 'wrapped.hero_month')}
				</p>
				<div class="content-in mt-5 flex flex-wrap items-center gap-5">
					<button
						class="flex cursor-pointer items-center gap-2.5 rounded-full bg-white px-7 py-3.5 font-extrabold text-[#2a0d10] transition-transform hover:scale-[1.03]"
						onclick={() => open()}
					>
						<HugeiconsIcon icon={PlayIcon} class="h-5 w-5" />
						{t('wrapped.start')}
					</button>
					<div class="flex" aria-hidden="true">
						{#each recap!.topArtists.slice(0, 5) as a, i (i)}
							<img
								src={thumb(faceOf(a), 120)}
								alt=""
								class="size-12 rounded-full border-[3px] border-black/70 bg-muted object-cover {i ? '-ml-3' : ''}"
								onerror={coverMissed}
							/>
						{/each}
					</div>
				</div>
			{:else if recap}
				<h2 class="mt-3 text-2xl font-extrabold">{t('wrapped.too_little_title')}</h2>
				<p class="mt-1 max-w-xl font-medium text-foreground/85">
					{t('wrapped.too_little', { plays: MIN_PLAYS, minutes: MIN_MINUTES })}
				</p>
				<div class="mt-5 grid max-w-xl gap-4 @xl:grid-cols-2">
					{#each [[t('wrapped.so_far_plays', { n: recap.plays, total: MIN_PLAYS }), recap.plays / MIN_PLAYS], [t('wrapped.so_far_minutes', { n: minutes, total: MIN_MINUTES }), minutes / MIN_MINUTES]] as [label, part] (label)}
						<div>
							<div class="text-sm font-bold">{label}</div>
							<div class="mt-2 h-2.5 overflow-hidden rounded-full bg-white/20">
								<div class="h-full rounded-full bg-white" style="width:{Math.min(100, Number(part) * 100)}%"></div>
							</div>
						</div>
					{/each}
				</div>
				<Button href="/search" class="mt-6 gap-2 rounded-full">
					<HugeiconsIcon icon={Search01Icon} class="h-4 w-4" />
					{t('wrapped.explore')}
				</Button>
			{/if}
		</div>
		{#if collage.length}
			<div class="content-in mr-6 hidden shrink-0 rotate-[-10deg] grid-cols-3 gap-2.5 @4xl:grid" aria-hidden="true">
				{#each collage as c, i (i)}
					<img
						src={thumb(c, 226)}
						alt=""
						draggable="false"
						class="size-24 rounded-2xl bg-muted object-cover shadow-xl @6xl:size-28"
						onerror={coverMissed}
					/>
				{/each}
			</div>
		{/if}
	</div>

	{#if recap && enough}
		<div class="content-in mt-4 grid gap-3 @2xl:grid-cols-2 @5xl:h-80 @5xl:grid-cols-[1.35fr_1fr_2fr]">
			<button
				class="{tile} flex min-h-72 flex-col justify-between @5xl:min-h-0"
				style="background:linear-gradient(135deg, #3a2bd9, #7b2ff7 55%, #c02fd6)"
				onclick={() => open('minutes')}
			>
				<span>
					<span class="{kicker} block">{t('wrapped.your_minutes')}</span>
					<span class="mt-2 block text-7xl font-black leading-none tracking-[-0.05em] tabular-nums">{num.format(minutes)}</span>
					<span class="mt-1.5 block font-bold text-white/95">{t('wrapped.minutes_word')}</span>
				</span>
				<span class="flex w-full items-end {bars.length > 12 ? 'gap-0.5' : 'gap-2'}" aria-hidden="true">
					{#each bars as b, i (i)}
						<span class="min-w-0 flex-1 text-center">
							<span class="flex h-24 items-end">
								<span
									class="w-full rounded-t-md {b.top ? 'bg-[#ffd166]' : 'bg-white/35'}"
									style="height:{Math.max(4, b.at * 100)}%"
								></span>
							</span>
							<span class="mt-1.5 block h-4 text-xs font-bold {b.top ? '' : 'text-white/85'}">{b.label}</span>
						</span>
					{/each}
				</span>
			</button>
			{#if artist}
				{@render photoTile(t('wrapped.rank_one'), artist.name, faceOf(artist), 'artists', listened(artist.secs, tag))}
			{/if}
			<!-- Three or two of them fill the same room as four. -->
			<div
				class="grid min-h-72 auto-rows-fr grid-cols-2 gap-3 @2xl:col-span-2 @5xl:col-span-1 @5xl:min-h-0 [&>:last-child:nth-child(odd)]:col-span-2 {artist
					? ''
					: '@5xl:col-span-2'}"
			>
				{#if who}
					<button
						class="{tile} flex flex-col justify-between"
						style="background:linear-gradient(135deg, #1e1b4b, #4a35a0)"
						onclick={() => open('personality')}
					>
						<span class={kicker}>{t('wrapped.your_personality')}</span>
						<HugeiconsIcon icon={EMBLEMS[who]} class="absolute right-4 top-4 size-11 text-[#ffe066]" />
						<span class="font-heading text-2xl font-black leading-tight tracking-tight">{t(`wrapped.personality.${who}`)}</span>
					</button>
				{/if}
				{#if genre}
					<button class="{tile} flex flex-col justify-between bg-[#d81b55]" onclick={() => open('final')}>
						<span class={kicker}>{t('wrapped.your_genre')}</span>
						<img
							src={thumb(artist?.thumbnail, 226)}
							alt=""
							class="absolute -bottom-4 -right-4 -z-10 size-28 rotate-[18deg] rounded-2xl object-cover shadow-xl"
							onerror={coverMissed}
						/>
						<span class="max-w-[65%] font-heading text-2xl font-black leading-tight tracking-tight">{genre}</span>
					</button>
				{/if}
				{#if song}{@render photoTile(t('wrapped.your_song'), song.title, song.thumbnail, 'songs')}{/if}
				{#if album}{@render photoTile(t('wrapped.your_album'), album.title, album.thumbnail, 'albums')}{/if}
			</div>
		</div>
	{/if}
</div>

<div class="@container p-6">
	{#if error}
		<ErrorState message={error} onRetry={() => load(period)} />
	{:else if !recap}
		<Skeleton class="h-80 w-full rounded-3xl" />
	{:else if songs.length}
		<!-- A few songs share their lines with the few artists and records there are. -->
		<div class="flex flex-col gap-9 {songs.length > FEW ? '' : '@4xl:flex-row'}">
			<section class="content-in @container min-w-0 flex-1">
				<div class="flex flex-wrap items-center justify-between gap-x-6">
					<SectionHeading title={enough ? listTitle : t('wrapped.so_far')} />
					<div class="mb-3 flex gap-2">
						<Button size="sm" class="gap-2 rounded-full" onclick={() => play(0)}>
							<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" /> {t('common.play_all')}
						</Button>
						<Button size="sm" variant="outline" class="gap-2 rounded-full" onclick={() => openNewPlaylist(songs, listTitle)}>
							<HugeiconsIcon icon={Playlist02Icon} class="h-4 w-4" /> {t('wrapped.list_save')}
						</Button>
					</div>
				</div>
				<!-- Down each column, so the rows read in the list's own order. -->
				<div class="gap-x-6 {songs.length > FEW ? '@2xl:columns-2' : ''} {songs.length > 8 ? '@5xl:columns-3' : ''}">
					{#each recap.topSongs as s, i (s.song.video_id)}
						<div class="break-inside-avoid">
							<TrackRow
								song={s.song}
								compact
								index={i}
								note={t('library.play_count', { count: num.format(s.plays) })}
								active={s.song.video_id === playback.now?.videoId}
								onplay={() => play(i)}
								onAdd={() => openAddToPlaylist(s.song)}
							/>
						</div>
					{/each}
				</div>
			</section>
			{#if shelves.length}
				<div class="flex min-w-0 max-w-full flex-col gap-9 {songs.length > FEW ? '' : 'basis-[33rem]'}"><Shelves sections={shelves} /></div>
			{/if}
		</div>
	{/if}
</div>
