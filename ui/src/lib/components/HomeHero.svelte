<script lang="ts">
	// "Tu sonido de hoy": the day's artist across the top of Home, and one button that plays the day.
	// The same section as Aura Android's (`AuraHomeHero.kt`). Without anybody to show it falls back a
	// step at a time: the first quick pick's cover, then a plain greeting over an accent wash.
	import { HugeiconsIcon, type IconSvgElement } from '@hugeicons/svelte';
	import { ChampionIcon, Download04Icon, FavouriteIcon, ShuffleIcon } from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import { fitName } from '$lib/fittitle.svelte';
	import ArtistMotion from '$lib/components/ArtistMotion.svelte';
	import RequestTile from '$lib/components/RequestTile.svelte';
	import { forYou, loadTodayMotion, playToday, quickPicks, todayHero, todayMotionKey } from '$lib/foryou.svelte';
	import PlayBadge from '$lib/components/PlayBadge.svelte';
	import { playTasteMix, smartHome } from '$lib/smarthome.svelte';
	import { auth, library, np, personal, ui } from '$lib/player.svelte';
	import { dropCover, seekCover, songPicture } from '$lib/songcover.svelte';
	import { thumb, wideThumb } from '$lib/thumb';
	import { pageTop } from '$lib/topglass.svelte';
	import { t, type TranslationKey } from '$lib/i18n.svelte';

	// Fixed at mount — a greeting that flips mid-session is uncanny.
	const hour = new Date().getHours();
	const daypartKey: TranslationKey =
		hour < 5
			? 'home.good_night'
			: hour < 12
				? 'home.good_morning'
				: hour < 18
					? 'home.good_afternoon'
					: 'home.good_evening';
	const firstName = $derived(auth.account?.name?.split(' ')[0]);

	const quick = $derived(quickPicks());
	const hero = $derived(todayHero());
	const first = $derived(quick[0]);
	const cover = $derived(songPicture(first?.video_id, first?.thumbnail));
	const queued = $derived(quick.length > 0 || !!hero);
	const lead = $derived(hero?.artist.name ?? first?.artists);
	const faces = $derived(
		hero?.faces ??
			[...new Set(quick.flatMap((s) => (s.thumbnail ? [s.thumbnail] : [])))].slice(0, 3)
	);

	// Google's CDN doesn't serve every rewritten size, so a miss steps down to the URL as it came and
	// then to nothing, never to a broken-image glyph.
	const sources = $derived(
		!personal.home.backdrop
			? []
			: hero
				? [wideThumb(hero.photo, 1920), hero.photo]
				: forYou.heroReady && cover
					? [thumb(cover, 1200)!, cover]
					: []
	);
	let missed = $state(0);
	$effect(() => {
		void sources;
		missed = 0;
	});

	/** Shortcuts under the title, in Android's colours. A new one is a row here. */
	type Tile = { href: string; title: string; note: string; icon: IconSvgElement; colors: string };
	const liked = $derived(library.items.find((i) => i.id === api.LIKED_MUSIC_ID));
	const tiles = $derived<Tile[]>([
		...(auth.account?.signedIn
			? [
					{
						href: `/playlist/${api.LIKED_MUSIC_ID}`,
						title: t('home.tile_liked'),
						note: liked?.subtitle?.split('•').at(-1)?.trim() || t('home.tile_liked_note'),
						icon: FavouriteIcon,
						colors: '#FF5C8A, #B3205C'
					}
				]
			: []),
		{
			href: '/downloads',
			title: t('home.tile_downloads'),
			note: t('home.tile_downloads_note'),
			icon: Download04Icon,
			colors: '#1FC9B0, #0B6E6E'
		},
		...(forYou.taste.length
			? [
					{
						href: `/playlist/${api.ON_REPEAT_ID}`,
						title: t('home.tile_top'),
						note: t('home.tile_top_note'),
						icon: ChampionIcon,
						colors: '#FFB547, #B5620B'
					}
				]
			: [])
	]);
</script>

<header class="relative">
	<!-- Under the chips and the first section, inside the stacking context home's wrapper opens
	     (`isolate`). The fade is painted over the photo rather than masked out of it: a mask puts the
	     picture on a layer of its own, which WebKitGTK re-rasterizes on every scroll frame. -->
	<div
		class="page-wash pointer-events-none absolute right-0 -z-10 h-[42rem] overflow-hidden"
		style="top:calc(-1 * var(--home-top, 0px))"
		aria-hidden="true"
	>
		{#if sources[missed]}
			{#key sources[missed]}
				<img
					src={sources[missed]}
					alt=""
					class="absolute inset-0 h-full w-full object-cover object-[center_22%]"
					draggable="false"
					onload={() => !hero && seekCover(first)}
					onerror={() => {
						if (hero || missed + 1 < sources.length || !dropCover(first?.video_id)) missed += 1;
					}}
				/>
			{/key}
			<!-- Held as soon as Home is scrolled: from there the glass on top blurs whatever is under it,
			     and over a moving picture it would do so on every frame. -->
			<ArtistMotion
				artist={todayMotionKey()}
				load={loadTodayMotion}
				still={pageTop.scrolled || np.open || ui.theaterOpen}
				class="object-[center_22%]"
			/>
			<div
				class="absolute inset-0 bg-gradient-to-b from-background/45 via-background/10 via-35% to-background"
			></div>
			<div
				class="absolute inset-0 bg-gradient-to-r from-background/80 via-background/35 via-40% to-transparent to-65%"
			></div>
		{:else}
			<!-- Inline so it can't be lost to a stale dev stylesheet; it rides --primary so every theme
			     gets its own. -->
			<div
				class="absolute inset-0 opacity-[0.22]"
				style="background:radial-gradient(90% 75% at 20% 0%, var(--primary) 0%, transparent 70%)"
			></div>
			<div class="absolute inset-0 bg-gradient-to-b from-transparent to-background"></div>
		{/if}
	</div>

	<div class="px-6 pb-2 pt-5">
		<p class="text-xs font-bold tracking-[0.16em]">AURA HI-RES</p>
		<p class="mt-2 text-[15px] font-semibold uppercase">
			{t(daypartKey)}{#if firstName},
				<span class="text-primary">{firstName}</span>{/if}
		</p>
		<!-- The badge sits at the end of the title's block, over the picture. -->
		<div class="flex max-w-3xl items-end gap-10">
			<div class="min-w-0">
				<h1
					class="mt-2 max-w-[6em] text-balance font-heading text-6xl font-black leading-[0.98] tracking-[-0.04em] xl:text-[5rem]"
				>
					{t('home.today_title')}
				</h1>
				<div class="mt-4 flex h-9 items-center gap-3">
					{#if lead}
						<div class="flex shrink-0">
							{#each faces as face, i (face)}
								<img
									src={thumb(face, 96)}
									alt=""
									draggable="false"
									style="max-width:none;z-index:{3 - i}"
									class="relative h-9 w-9 rounded-full border-2 border-background object-cover object-[center_20%] {i
										? '-ml-3'
										: ''}"
								/>
							{/each}
						</div>
						<p class="min-w-0 truncate text-base text-foreground/75">
							{t('home.starts_with')}
							<b class="font-semibold text-foreground">{lead}</b>
						</p>
					{/if}
				</div>
			</div>
			<PlayBadge
				label={t('a11y.play_item', { title: t('home.today_title') })}
				disabled={!queued}
				onclick={playToday}
			/>
		</div>
		{#if tiles.length}
			<div class="mt-7 flex max-w-3xl flex-wrap gap-3">
				{#each tiles as tile (tile.href)}
					<a
						href={tile.href}
						class="flex w-52 items-center gap-3 rounded-2xl px-4 py-3 text-white hover:brightness-110"
						style="background:linear-gradient(135deg, {tile.colors})"
					>
						<HugeiconsIcon icon={tile.icon} class="h-5 w-5 shrink-0" />
						<span class="min-w-0 flex-1">
							<span class="block text-sm font-bold [overflow-wrap:anywhere]" {@attach fitName(tile.title)}>{tile.title}</span>
							<span class="block truncate text-xs text-white/85">{tile.note}</span>
						</span>
					</a>
				{/each}
				{#if forYou.taste.length}
					<button
						onclick={playTasteMix}
						disabled={smartHome.mixing}
						class="flex w-52 cursor-pointer items-center gap-3 rounded-2xl px-4 py-3 text-left text-white hover:brightness-110 disabled:cursor-default disabled:opacity-60"
						style="background:linear-gradient(135deg, #9B6BFF, #5A2BB8)"
					>
						<HugeiconsIcon icon={ShuffleIcon} class="h-5 w-5 shrink-0" />
						<span class="min-w-0 flex-1">
							<span class="block text-sm font-bold [overflow-wrap:anywhere]" {@attach fitName(t('home.smart.taste_mix'))}>{t('home.smart.taste_mix')}</span>
							<span class="block truncate text-xs text-white/85">{t('home.smart.taste_mix_note')}</span>
						</span>
					</button>
				{/if}
			</div>
		{/if}
	</div>
	<div class="px-6 pb-4"><RequestTile /></div>
</header>
