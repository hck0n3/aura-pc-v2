<script lang="ts">
	import { openFloat } from '$lib/float.svelte';
	import { fade, fly, scale } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import { beforeNavigate, goto } from '$app/navigation';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		Maximize01Icon,
		Minimize01Icon,
		FullScreenIcon,
		PictureInPictureOnIcon,
		Mic01Icon,
		PlayIcon,
		PauseIcon,
		Queue01Icon,
		Video01Icon,
		VideoOffIcon,
		VolumeHighIcon,
		VolumeMute02Icon
	} from '@hugeicons/core-free-icons';
	import CoverFallback from './CoverFallback.svelte';
	import * as Tabs from '$lib/components/ui/tabs';
	import * as api from '$lib/api';
	import {
		coverDrawn,
		np,
		openAddToPlaylist,
		pageCover,
		playback,
		prefs,
		ui,
		wheelVolume
	} from '$lib/player.svelte';
	import {
		canSwitch,
		claimVideo,
		parkVideo,
		pickVersion,
		setHole,
		showVideo,
		video,
		videoSide,
		view as windowView
	} from '$lib/video.svelte';
	import { artRoom } from '$lib/artroom.svelte';
	import { typing } from '$lib/shortcuts';
	import { appearance } from '$lib/theme.svelte';
	import { t } from '$lib/i18n.svelte';
	import { isMissingThumb, thumb } from '$lib/thumb';
	import ArtistLine from './ArtistLine.svelte';
	import SourceLine from './SourceLine.svelte';
	import QueueList from './QueueList.svelte';
	import LyricsView from './LyricsView.svelte';
	import TrackMenu from './TrackMenu.svelte';
	import Ambient from './Ambient.svelte';
	import CoverLyric from './CoverLyric.svelte';
	import VideoQuality from './VideoQuality.svelte';
	import CanvasCover from './CanvasCover.svelte';
	import { liquid } from '$lib/liquid';
	import { fitBig } from '$lib/fittitle.svelte';
	import { songLinks } from '$lib/songlinks.svelte';

	// Off in settings, this view drops its tabs and the queue/lyrics panels stay in charge of both
	// (see +layout): they paint above this (z-30 over z-20), so all this needs is to hand back the
	// width they take at lg+ instead of letting them cover a third of the artwork. Below lg they're
	// a scrimmed overlay and there's nothing to shrink into. In tabbed mode both are always closed.
	// `onLyrics` opens the lyrics panel, which +layout owns: the lyric line's click when untabbed.
	let {
		queueOpen,
		lyricsOpen,
		onLyrics
	}: { queueOpen: boolean; lyricsOpen: boolean; onLyrics: () => void } = $props();
	const tabbed = $derived(appearance.tabbedPlayer);
	// The two layouts (Settings > Appearance > Classic player layout). One component, so both
	// share every behaviour below: the video hole, the backdrop click, the wheel volume, Esc. Only
	// the markup differs. The new one is the default, the original is opt-in.
	const stage = $derived(!appearance.classicPlayer);
	// New layout, with the artwork as the picture: it fills the view's height from the left edge and
	// dissolves into the background, with the title over its foot. A video keeps its own frame.
	const cine = $derived(stage && !showVideo());
	// ponytail: mirrors QueuePanel / LyricsPanel's w-80, keep in sync if those change.
	const panels = $derived(Number(queueOpen) + Number(lyricsOpen));
	// The new layout runs on behind them, so there is no bare strip round a floating panel.
	const inset = $derived(
		(stage ? ['', 'lg:pr-80', 'lg:pr-[40rem]'] : ['', 'lg:right-80', 'lg:right-[40rem]'])[panels]
	);

	// Going somewhere means the user wants that page, not this one: minimise. The player bar brings
	// it back. beforeNavigate (not a pathname effect) so clicking the tab you're already on counts.
	beforeNavigate(() => (np.open = false));

	// Clicking the empty space around the artwork closes the view (#302), the way a dialog's
	// backdrop does. `data-np-keep` marks the regions that own their clicks: the picture (with its
	// title, in the new layout), the Song/Video switch, and the queue/lyrics column. Anything added
	// straight to the view outside those closes it.
	// Judged by the press, not only the release: dragging a queue row (or a lyrics scroll) and
	// releasing over the backdrop retargets the click at the common ancestor, which is this. Both
	// ends of the drag are checked, because the retarget happens whichever way it ran: a selection
	// started on the backdrop and finished over the lyrics lands the click here too.
	const keeps = (t: EventTarget | null) => !!(t as Element | null)?.closest?.('[data-np-keep]');
	let pressedKeep = false;
	let releasedKeep = false;
	function onBackdropClick(e: MouseEvent) {
		if (!appearance.emptyClickClosesPlayer || pressedKeep || releasedKeep || keeps(e.target)) return;
		np.open = false;
	}

	// Enlarged lyrics take the whole view, the picture and the tab strip included. A class swap
	// rather than unmounting the tabs: LyricsView must survive it or it refetches and loses its
	// scroll position.
	let big = $state(false);
	/** A tab in the new layout. The glyphs wait for a column with room for them. */
	const pill =
		'h-8 flex-none gap-2 rounded-full border-0 px-3 xl:px-3.5 max-xl:[&_svg]:hidden data-active:bg-primary data-active:text-primary-foreground dark:data-active:bg-primary dark:data-active:text-primary-foreground data-active:hover:text-primary-foreground dark:data-active:hover:text-primary-foreground';
	/** The picture's box, for the ambient light to glow around. */
	let picBox = $state<HTMLElement | null>(null);
	$effect(() => {
		if (np.tab !== 'lyrics') big = false; // nothing to enlarge on the queue tab
	});
	// The title is written large here, so the player bar under it leaves its own out.
	$effect(() => {
		np.titled = stage && !big;
		return () => (np.titled = false);
	});
	// The lyric line under the cover opens the lyrics page: tabbed, the enlarged lyrics tab (Esc
	// steps back to the cover); otherwise the lyrics panel, like the player bar's button.
	function openLyrics() {
		if (!tabbed) return onLyrics();
		np.tab = 'lyrics';
		big = true;
	}

	// Esc steps back one level: out of the enlarged lyrics, then out of the view. A dialog or menu
	// over this one already took the key (bits-ui preventDefaults it), and theater mode, which
	// covers this view, has its own Esc.
	function onKey(e: KeyboardEvent) {
		if (e.key !== 'Escape' || e.defaultPrevented || ui.theaterOpen || ui.float || typing(e.target)) return;
		e.preventDefault();
		if (big) big = false;
		else np.open = false;
	}

	// Google's CDN doesn't serve every rewritten size for every image (see MediaCard), and at this
	// size a broken-image glyph *is* the page. So step down until one loads: crisp, then the size
	// proven everywhere else in the app, then the 120 the player bar is already showing for this
	// very track, and only then a music note.
	let attempt = $state(0);
	let bgFailed = $state(false);
	$effect(() => {
		playback.now?.thumbnail; // re-arm on every track change
		attempt = 0;
		bgFailed = false;
	});
	const srcs = $derived([1200, 400, 120].map((px) => thumb(playback.now?.thumbnail, px)));
	const src = $derived(srcs[attempt]);
	const imgFailed = () => attempt++;

	// New layout: the cover lights the room it dissolves into, a wash baked from it and a mesh off its
	// colour. Shared with theater mode (`artroom.svelte.ts`). Idle in the original layout, which blurs
	// the 120px cover live instead.
	const room = artRoom(() => stage);

	// New layout: a video's width, from the height the title block leaves. The cap stops it drifting
	// into an empty half on a 4K window.
	// ponytail: 11rem is the block under the picture at its largest (the lyric line's two lines
	// and its gaps, two lines of title, the artist line) added up, not measured. Raise it if that
	// grows. `wantedVideoHeight` in player.svelte.ts mirrors it.
	const VIDEO_SIDE = 'min(100cqw, (100cqh - 11rem) * 16 / 9, 80rem)';

	// Clicking the artwork toggles playback, and flashes the action just taken over it so the click
	// visibly did something. Read `paused` before the toggle: the backend event that flips it is a
	// round trip away, and the icon has to be right on the frame the user clicked.
	let flash: 'play' | 'pause' | null = $state(null);
	let flashTimer: ReturnType<typeof setTimeout>;
	function toggle() {
		flash = playback.paused ? 'play' : 'pause';
		clearTimeout(flashTimer);
		flashTimer = setTimeout(() => (flash = null), 220);
		api.togglePause();
	}

	// Scrolling the artwork is the volume, same step as the slider. The level only draws while the
	// gesture is live (plus a second to read it) so the artwork is otherwise untouched.
	let volFlash = $state(false);
	let volTimer: ReturnType<typeof setTimeout>;
	function onWheel(e: WheelEvent) {
		wheelVolume(e);
		volFlash = true;
		clearTimeout(volTimer);
		volTimer = setTimeout(() => (volFlash = false), 1000);
	}

	// The queue row for what's playing: it carries the album link (the title's) and what the ⋮ menu
	// needs, which the now-playing event does not. Matched on videoId so a mid-advance mismatch can't
	// point either at the previous song.
	const currentSong = $derived.by(() => {
		const cur = playback.queue.items[playback.queue.currentIndex];
		return cur?.video_id === playback.now?.videoId ? cur : null;
	});
	const local = $derived(!!playback.now && api.isLocalId(playback.now.videoId));
	const links = songLinks();
	const albumId = $derived(links.albumId);
	const album = $derived(playback.now?.album ?? currentSong?.album);
	const year = $derived(currentSong?.year);

	// Linux: the picture is drawn by mpv underneath the page, and the box below is a hole it shows
	// through (src-tauri/src/nativevideo.rs). Not while the view flies in or out: the box moves every
	// frame then, and the picture underneath cannot follow. The end of the fly is what settles it,
	// never a timer: the fly starts only once the view's first frame is out, so after a slow one a
	// 340 ms timer measured the box mid-flight, and a transform fires no observer to correct it
	// (the picture sat 186 px low). Reopened mid-flight out, the view is the same component flying
	// back in, and that fly's end settles it the same way.
	// Closing pauses this component, and a paused component runs no effects or class updates until
	// the fly is over, so the picture stayed up for all of it. The outro's start is an event, which
	// still fires: it takes the hole away itself, and `inert:` (Svelte sets it on the view for the
	// fly out) paints the view and the box over the picture meanwhile.
	let settled = $state(false);
	let view: HTMLElement;
	$effect(() => {
		// Mounted without a fly (the intro only plays when the view itself opens), so no introend
		// is coming. By the first frame Svelte has started the fly if there is one.
		const frame = requestAnimationFrame(() => {
			if (!view.getAnimations().length) settled = pageCover.player = true;
		});
		return () => {
			cancelAnimationFrame(frame);
			pageCover.player = false;
		};
	});

	/** Report the hole's box whenever it moves, and none while the window is hidden (the tray, the
	 *  mini player): mpv then stops decoding the picture, and picks it up in step on the way back. */
	function holeFor(el: HTMLElement) {
		// Theater mode paints over the whole window, so nobody would see the picture.
		if (!settled || ui.theaterOpen || ui.float || !windowView.visible) return;
		const measure = () => {
			if (document.hidden) return setHole(null);
			const r = el.getBoundingClientRect();
			setHole({ x: r.left, y: r.top, w: r.width, h: r.height });
		};
		// The box, the window, and this view: every layout change that moves the box also resizes
		// one of them. The view is the one that only moves it: collapsing the sidebar widens the view
		// and slides the box over at the same size, which left the picture where the box had been.
		const ro = new ResizeObserver(measure);
		ro.observe(el);
		ro.observe(document.documentElement);
		const view = el.closest('[data-np-view]');
		if (view) ro.observe(view);
		// The picture and what sits under it: the lyric line opening or closing under a video
		// changes this group's height, and the group, centred, moves the box without resizing it.
		const group = el.closest('[data-np-keep]');
		if (group) ro.observe(group);
		document.addEventListener('visibilitychange', measure);
		return () => {
			ro.disconnect();
			document.removeEventListener('visibilitychange', measure);
			setHole(null);
		};
	}
</script>

<svelte:window onkeydown={onKey} />

{#snippet mode(on: boolean, label: string)}
	<button
		type="button"
		onclick={() => pickVersion(on)}
		aria-pressed={videoSide() === on}
		class="cursor-pointer rounded-full px-4 py-1 text-sm font-medium transition-colors {videoSide() ===
		on
			? 'bg-background text-foreground shadow-sm'
			: 'text-muted-foreground hover:text-foreground'}"
	>
		{label}
	</button>
{/snippet}

<!-- Both layouts: the volume level while the wheel is live, middle left of the picture, on a plate:
     it sits over whatever the picture is, so it needs its own background to stay readable. Theme
     tokens, same primary-on-muted as the volume slider in the player bar. -->
{#snippet volPlate()}
	<div
		transition:fade={{ duration: 120 }}
		data-glass
		{@attach liquid}
		class="pointer-events-none absolute {cine ? 'left-[30%]' : 'left-3'} top-1/2 z-10 flex -translate-y-1/2 flex-col items-center gap-2 rounded-full border bg-popover/90 px-2 py-3 text-popover-foreground"
	>
		<HugeiconsIcon
			icon={VolumeHighIcon}
			altIcon={VolumeMute02Icon}
			showAlt={playback.volume === 0}
			class="h-4 w-4"
		/>
		<div class="relative h-24 w-1 overflow-hidden rounded-full bg-muted">
			<div
				class="absolute inset-x-0 bottom-0 rounded-full bg-primary"
				style="height:{playback.volume}%"
			></div>
		</div>
		<!-- Three digits wide at every level, or the plate grows a few px at 100 (#336). -->
		<span class="w-[3ch] text-center text-[10px] tabular-nums">{playback.volume}</span>
	</div>
{/snippet}

<!-- Both layouts: the play/pause button over the picture, and the picture in it. -->
{#snippet picture()}
	<button type="button" onclick={toggle} aria-label={t('a11y.play_pause')} class="block w-full cursor-pointer" data-ctx-button>
		{#if flash}
			<!-- No backdrop-blur: re-blurring the plate on every frame of the scale is what made this
			     stutter on WebKitGTK. Transform and opacity only. -->
			<div
				in:scale={{ start: 0.7, duration: 150, easing: cubicOut }}
				out:scale={{ start: 1.3, duration: 320, easing: cubicOut }}
				class="pointer-events-none absolute inset-0 z-10 flex items-center justify-center"
			>
				<div class="rounded-full bg-black/55 p-3.5 text-white">
					<!-- icon is frozen at mount, so swap via showAlt, not a ternary. -->
					<HugeiconsIcon
						icon={PauseIcon}
						altIcon={PlayIcon}
						showAlt={flash === 'play'}
						class="h-7 w-7"
					/>
				</div>
			</div>
		{/if}
		<!-- The picture is not built here. VideoSurface owns it so it survives this view being
		     closed, and this is where it gets moved to while the view is open. `display: contents`
		     so the wrapper generates no box of its own and the video's `w-full` still resolves
		     against the button. -->
		{#if prefs.nativeVideo}
			<!-- Transparent once the picture is up (+layout paints everything around it), black until
			     then, and black again while the view flies out. -->
			{#if showVideo()}
				<div
					class="aspect-video w-full rounded-2xl inert:bg-black {video.hole ? '' : 'bg-black'}"
					{@attach holeFor}
				></div>
			{/if}
		{:else}
			<!-- Not while theater mode is up: it borrows the picture, and this takes it back when
			     theater closes (the attachment re-runs on the flag). -->
			<div
				class="contents"
				{@attach (box: HTMLElement) => {
					if (ui.theaterOpen || ui.float) return;
					claimVideo(box);
					return () => parkVideo(box);
				}}
			></div>
		{/if}
		<!-- The artwork, when the video above isn't the picture. In the new layout a new track's cover
		     settles in: the one motion there, and it says the song changed. -->
		{#if !showVideo()}
			{#if stage}
				{#key playback.now?.videoId}
					<div in:scale={{ start: cine ? 1.03 : 0.96, duration: 360, easing: cubicOut }} class="relative">
						{@render cover()}
					</div>
				{/key}
			{:else}
				{@render cover()}
			{/if}
		{/if}
	</button>
{/snippet}

{#snippet cover()}
	{#if src && attempt < srcs.length}
		<!-- The 120 underneath is the one the player bar already has for this track, so it paints on
		     the frame the track changes. Without it an <img> keeps showing the *previous* track's
		     picture for as long as this one's fetch takes (#77): 720 is a size nothing else in the
		     app asks for, so it is always a cold request. -->
		<img
			{src}
			alt=""
			onerror={imgFailed}
			onload={(e) => (isMissingThumb(e) ? imgFailed() : coverDrawn(e))}
			style={srcs[2] ? `background-image:url(${srcs[2]})` : undefined}
			class="aspect-square w-full bg-cover object-cover {stage ? '' : 'rounded-2xl shadow-2xl'}"
		/>
	{:else}
		<div
			class="flex aspect-square w-full items-center justify-center bg-muted {stage ? '' : 'rounded-2xl'}"
		>
			<CoverFallback large />
		</div>
	{/if}
	<CanvasCover visible={!ui.theaterOpen} class={stage ? '' : 'rounded-2xl'} />
{/snippet}

<!-- Both layouts: queue and lyrics as tabs. In the new layout they are written straight on the view,
     with no panel round them, and the lyrics are larger.
     `relative z-0` there gives the scroller inside its own stacking context: without one, the
     cover's scale-in next door blanks its scrollbar on WebKitGTK while it runs
     (docs/UI-PERFORMANCE.md). -->
{#snippet tabs()}
	<div
		class="flex min-h-0 flex-col {big
			? 'flex-1'
			: `w-full ${stage ? 'md:w-(--col)' : 'md:w-[22rem] xl:w-[26rem]'}`} {stage
			? 'relative z-0 md:pr-3'
			: ''}"
		data-np-keep
	>
		<Tabs.Root
			value={np.tab}
			onValueChange={(v) => (np.tab = v as typeof np.tab)}
			class="min-h-0 flex-1 {stage ? 'gap-0' : ''}"
		>
			<div
				class="flex items-center gap-2 {stage ? 'shrink-0 px-4 pt-3 pb-1' : ''} {big ? 'justify-end' : ''}"
			>
				<!-- Same two glyphs the player bar uses for the queue and lyrics buttons. -->
				<Tabs.List
					class={big ? 'hidden' : stage ? 'mr-auto bg-foreground/[0.07] p-1 group-data-horizontal/tabs:h-10' : 'flex-1'}
				>
					<Tabs.Trigger value="queue" class={stage ? pill : 'gap-2.5'}>
						<HugeiconsIcon icon={Queue01Icon} class="h-4 w-4" />
						{t('player.queue')}
					</Tabs.Trigger>
					<Tabs.Trigger value="lyrics" class={stage ? pill : 'gap-2.5'}>
						<HugeiconsIcon icon={Mic01Icon} class="h-4 w-4" />
						{t('player.lyrics')}
					</Tabs.Trigger>
				</Tabs.List>
				{#if np.tab === 'lyrics'}
					<button
						type="button"
						onclick={() => (big = !big)}
						class="flex cursor-pointer items-center justify-center text-muted-foreground transition-colors hover:text-foreground {stage
							? 'size-9 shrink-0 rounded-full bg-foreground/[0.07] hover:bg-foreground/15'
							: 'rounded-md p-1.5'}"
						aria-label={big ? t('player.shrink_lyrics') : t('player.enlarge_lyrics')}
						title={big ? t('player.shrink_lyrics') : t('player.enlarge_lyrics')}
					>
						<!-- icon swap via altIcon/showAlt: `icon` is frozen at mount -->
						<HugeiconsIcon
							icon={Maximize01Icon}
							altIcon={Minimize01Icon}
							showAlt={big}
							class="h-4 w-4"
						/>
					</button>
				{/if}
			</div>
			<!-- Only the open tab is mounted: bits-ui keeps inactive content in the DOM, which would
			     leave LyricsView fetching lyrics for every track you never asked to see. -->
			{#if np.tab === 'queue'}
				<Tabs.Content value="queue" class="flex min-h-0 flex-col">
					<QueueList />
				</Tabs.Content>
			{:else}
				<Tabs.Content value="lyrics" class="flex min-h-0 flex-col">
					<LyricsView expanded={big} large={stage} />
				</Tabs.Content>
			{/if}
		</Tabs.Root>
	</div>
{/snippet}

<!-- New layout: what's playing. Title, then artists a step smaller and dimmer, close under it. Like,
     save and the ⋮ menu are the player bar's, right below. Right-clicking the title opens the menu. -->
{#snippet titles()}
			<h1
				class="font-heading font-bold tracking-tight {cine ? 'leading-[1.05]' : 'leading-[1.15]'} [overflow-wrap:anywhere]"
				style="font-size:{cine ? 'clamp(2rem, 4.8cqw, 4.5rem)' : 'clamp(1.25rem, var(--side) * 0.06, 2rem)'}"
				title={playback.now?.title}
			>
				{#if links.song}
					<!-- There is no page per song, so the title goes to its album. Never cut: a long title gets smaller and
					     takes more lines (`fitBig`). -->
					<button
						type="button"
						onclick={links.openAlbum}
						class="group block max-w-full cursor-pointer text-left"
					>
						<span
							class="block text-balance decoration-2 underline-offset-4 group-hover:underline"
							{@attach fitBig(playback.now?.title ?? '')}
						>
							{playback.now?.title}
						</span>
					</button>
				{:else}
					<span class="block text-balance" {@attach fitBig(playback.now?.title ?? '')}>
						{playback.now?.title ?? t('player.not_playing')}
					</span>
				{/if}
			</h1>
			<!-- Artists, then the album and its year (#664, `playerAlbum`), as theater shows them. -->
			<p class="flex min-w-0 flex-wrap items-baseline gap-x-2 {cine ? 'mt-2.5 text-lg' : 'mt-0.5 text-base'}">
				<ArtistLine
					runs={links.runs}
					onopen={playback.now?.live ? undefined : links.openArtists}
					text={playback.now?.artists ?? ''}
					class="text-muted-foreground"
				/>
				{#if album && appearance.playerAlbum}
					<span class="shrink-0 text-muted-foreground/60" aria-hidden="true">•</span>
					{#if albumId}
						<button
							type="button"
							onclick={() => goto(`/album/${encodeURIComponent(albumId)}`)}
							class="min-w-0 cursor-pointer text-left text-muted-foreground transition-colors [overflow-wrap:anywhere] hover:text-foreground hover:underline"
						>
							{album}
						</button>
					{:else}
						<span class="min-w-0 text-muted-foreground [overflow-wrap:anywhere]">{album}</span>
					{/if}
					{#if year}
						<span class="shrink-0 text-muted-foreground/60" aria-hidden="true">•</span>
						<span class="shrink-0 text-muted-foreground">{year}</span>
					{/if}
				{/if}
			</p>
			<SourceLine
				source={playback.now?.source}
				downloaded={playback.now?.downloaded}
				class={cine ? 'mt-2 text-base' : 'mt-1 text-sm'}
			/>
{/snippet}

<!-- Covers the page but not the sidebar (you navigate away to minimise) and not the player bar,
     which stays in charge of transport and paints above this on the way in and out. So nothing
     here plays, pauses or seeks: the bar right underneath already does.
     z-20 matches the highest a page uses for its own chrome (home's sticky mood chips) and wins the
     tie on DOM order, since <main> is static and its z-indexes land in the same stacking context.
     The player bar and the queue/lyrics panels come later/higher, so they still paint above.
     --rail is the sidebar's width, collapsed or not; the shell in +layout sets it. -->
<!-- The player bar's arrow, E and Esc are the keyboard
     equivalents of clicking the backdrop, so this stays a plain region rather than a control
     wrapping the whole view. -->
<!-- -bottom-px: at a fractional zoom (110%) the view rounded a pixel short of the player bar and
     the page behind showed through as a line (#661). The bar paints over the extra pixel. -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div
	transition:fly={{ y: '100%', duration: 320, easing: cubicOut }}
	onoutrostart={() => ((settled = pageCover.player = false), setHole(null))}
	onintroend={() => (settled = pageCover.player = true)}
	bind:this={view}
	onpointerdown={(e) => ((pressedKeep = keeps(e.target)), (releasedKeep = false))}
	onpointerup={(e) => (releasedKeep = keeps(e.target))}
	onclick={onBackdropClick}
	data-np-view
	class="absolute top-0 -bottom-px left-(--rail) right-0 z-20 flex overflow-hidden inert:bg-background {video.hole
		? ''
		: 'bg-background'} {stage ? '[container-type:size] [--tall:calc(100cqh+var(--chrome-top,0px)+var(--bar,0px))] [--art:min(var(--tall),100cqw+var(--rail)-var(--col)*0.85)] [--col:max(clamp(22rem,38cqw,38rem),100cqw-var(--tall))]' : 'justify-center [--np-pad:1.5rem] px-4 py-4 sm:px-6 sm:py-6 lg:px-10'} {inset}"
>
	<!-- The ambient light (Settings > Video): the video's colours spilling into the view around it. Not
	     under theater mode, which covers this view. -->
	{#if prefs.ambient && !appearance.lite && showVideo() && picBox && !ui.theaterOpen && !ui.float}
		<Ambient box={picBox} />
	{/if}

	{#if stage}
		<!-- === New layout ===
		     The cover fills the view's height from the left edge, under the rail and the titlebar, and
		     painted gradients take it into the background: to the right, where the tabs are, and down,
		     where the title is. No mask and no live filter: the loop playing on an animated cover would
		     run either on every frame (docs/UI-PERFORMANCE.md).
		     Not while a video plays. The video fills the view on its own, and on Linux everything
		     around mpv's picture is painted by +layout, so a layer here would cover the picture. -->
		{#if cine}
			{#if !big}
				<!-- A square as tall as the view, cut where the tabs need the room. -->
				<!-- svelte-ignore a11y_no_static_element_interactions -- wheel is the volume gesture -->
				<div
					class="absolute top-0 left-0 h-full overflow-hidden {tabbed
						? 'w-(--art) max-md:hidden'
						: 'w-[min(var(--tall),100cqw+var(--rail))]'}"
					onwheel={onWheel}
					data-np-keep
					data-ctx
				>
					<div class="relative aspect-square h-full">{@render picture()}</div>
					<div
						class="pointer-events-none absolute inset-0 bg-[linear-gradient(to_right,transparent_45%,color-mix(in_srgb,var(--background)_8%,transparent)_56%,color-mix(in_srgb,var(--background)_50%,transparent)_74%,color-mix(in_srgb,var(--background)_90%,transparent)_90%,var(--background)),linear-gradient(to_top,var(--background)_14%,color-mix(in_srgb,var(--background)_78%,transparent)_27%,color-mix(in_srgb,var(--background)_25%,transparent)_46%,transparent_62%),linear-gradient(to_bottom,color-mix(in_srgb,var(--background)_55%,transparent),transparent_6rem)]"
					></div>
					{#if volFlash}{@render volPlate()}{/if}
				</div>
			{/if}
			{#if appearance.artworkBackground}
				<!-- The rest of the view, lit by the cover: the cover pre-blurred into a small bitmap once
				     per track, and the mesh. Beside the cover it fades in where the cover fades out, so the
				     cover keeps its own colours; behind the enlarged lyrics it is the whole view. Nothing in
				     here moves, so the mask is painted once. -->
				<div
					class="pointer-events-none absolute inset-0 overflow-hidden {big
						? ''
						: tabbed
							? 'md:[mask-image:linear-gradient(to_right,transparent_calc(var(--art)*0.55),#000_var(--art))]'
							: '[mask-image:linear-gradient(to_right,transparent_calc(var(--tall)*0.55),#000_var(--tall))]'}"
				>
					{#key room.wash}
						{#if room.wash}
							<!-- Stretched to the view rather than cropped to it: at this blur nobody can see
							     the square has been stretched, and `cover` would throw away a third of its
							     colour. -->
							<div
								transition:fade={{ duration: 700 }}
								style="background-image:url({room.wash});background-size:100% 100%;{room.washVars}"
								class="absolute inset-0 opacity-[min(0.4,var(--wash-light))] dark:opacity-[min(0.5,var(--wash-dark))]"
							></div>
						{/if}
					{/key}
					<div class="absolute -inset-[15%]" style="background-image:{room.mesh}"></div>
					<!-- Back to the background at the foot, so the words over it read whatever the cover was. -->
					<div
						class="absolute inset-0 bg-[linear-gradient(to_top,var(--background),transparent_60%)] opacity-80"
					></div>
				</div>
			{/if}
		{/if}

		<!-- The stage: the video or the title over the cover. Untabbed there is no column beside it, so
		     it is the whole view. Over the cover only its own controls take the pointer. -->
		{#if !big}
			<section
				class="relative z-0 min-w-0 flex-1 flex-col px-6 pt-4 pb-6 lg:px-10 {tabbed
					? 'hidden md:flex'
					: 'flex'} {cine ? 'pointer-events-none' : ''}"
				data-fit-box={cine ? '' : undefined}
			>
				<!-- The user's choice, not what is on screen: "Video" stays picked while the
				     picture is still loading, and the artwork stands in until it arrives. -->
				{#if canSwitch()}
					<div
						class="pointer-events-auto flex shrink-0 rounded-full p-1 {cine
							? 'self-start bg-background/60'
							: 'mb-2 self-center bg-foreground/[0.07]'}"
						role="group"
						data-np-keep
					>
						{@render mode(false, t('player.song'))}
						{@render mode(true, t('player.video'))}
					</div>
				{/if}

				{#if cine}
					<div
						class="pointer-events-auto mt-auto max-w-full self-start"
						style="--side:44rem"
						data-np-keep
						data-ctx
					>
						<!-- The lyrics beside it already show the line. -->
						{#if appearance.coverLyric && !(tabbed && np.tab === 'lyrics')}
							<CoverLyric onopen={openLyrics} />
						{/if}
						{@render titles()}
					</div>
				{:else}
					<!-- A size container, so the picture can be sized against the space actually left
					     for it (cqw/cqh) instead of guessing at the window's chrome. -->
					<div class="flex min-h-0 flex-1 items-center justify-center [container-type:size]">
						<div style="--side:{VIDEO_SIDE};width:var(--side)" data-np-keep data-ctx>
							<!-- svelte-ignore a11y_no_static_element_interactions -- wheel is the volume gesture -->
							<div bind:this={picBox} class="relative" onwheel={onWheel}>
								{#if volFlash}{@render volPlate()}{/if}
								{@render picture()}
								<VideoQuality
									class="absolute top-3 right-3 z-10 rounded-[10px] bg-black/45 px-3 py-1.5 text-white hover:bg-black/65"
								/>
							</div>

							{#if appearance.coverLyric}<CoverLyric onopen={openLyrics} />{/if}

							<!-- Without the lyric line it keeps the gap that line's closed slot plus this
							     margin add up to. -->
							<div class="{appearance.coverLyric ? 'mt-3' : 'mt-6'} flex items-start gap-3">
								<div class="min-w-0 flex-1">{@render titles()}</div>
								<!-- Opens theater straight into cinema. data-np-keep: without it the backdrop
								     click handler treats this as a click outside and closes Now Playing, and its
								     hole teardown blanks the picture under theater. -->
								<button
									type="button"
									onclick={openFloat}
									class="flex size-10 shrink-0 cursor-pointer items-center justify-center rounded-full text-muted-foreground transition-colors hover:bg-foreground/10 hover:text-foreground"
									aria-label={t('player.float')}
									title={t('player.float')}
									data-np-keep
								>
									<HugeiconsIcon icon={PictureInPictureOnIcon} class="h-5 w-5" />
								</button>
								<button
									type="button"
									onclick={() => {
										video.cinema = true;
										ui.theaterOpen = true;
									}}
									class="flex size-10 shrink-0 cursor-pointer items-center justify-center rounded-full text-muted-foreground transition-colors hover:bg-foreground/10 hover:text-foreground"
									aria-label={t('player.fullscreen_video')}
									title="{t('player.fullscreen_video')} (F)"
									data-np-keep
								>
									<HugeiconsIcon icon={FullScreenIcon} class="h-5 w-5" />
								</button>
							</div>
						</div>
					</div>
				{/if}
			</section>
		{/if}
		{#if tabbed}{@render tabs()}{/if}
	{:else}
		<!-- === Original layout ===
		     The artwork itself, blurred to a wash, is the background: same trick as HomeHero, and it
		     needs no colour extraction (which a remote image would taint the canvas for anyway). The
		     120px variant is the one the player bar has already loaded for this track, so this costs
		     no request and nothing new to decode.
		     Two opacities because the wash sits on opposite grounds: over white it has to stay pale
		     enough for dark text, over near-black it can carry more colour before muted-foreground
		     stops reading. Turn them up together if it's too subtle.

		     Not while a video is playing. WebKitGTK re-runs this 40px blur for the damaged region on
		     every video frame, and the damaged region is the video, so the cost grows with the window.
		     Measured 2026-08-20 on a 1100px box, 720p30: with the wash 13 fps of video and 74ms UI
		     frames, without it 30 fps and 17ms. Layer promotion does not help (will-change,
		     translateZ(0) and contain:paint all measured as noise), and the cost tracks the blur
		     radius rather than the image. A video fills the view on its own, so there is nothing to
		     replace it with. -->
		{#if appearance.artworkBackground && !showVideo() && srcs[2] && !bgFailed}
			<img
				src={srcs[2]}
				alt=""
				onerror={() => (bgFailed = true)}
				class="pointer-events-none absolute inset-0 h-full w-full art-wash scale-110 object-cover opacity-30 blur-2xl dark:opacity-40"
			/>
		{/if}

		<!-- Capped and centred, so a wide window doesn't park the artwork in the middle of an empty
		     half with the tabs glued to the right edge. --art is the artwork's side: whichever is
		     smaller of the column's width and the height left over once the titlebar, the player bar
		     and this padding have had theirs, at 75% so the square doesn't dominate the view.
		     ponytail: 11rem is those three measured, not computed. The 0.75 leaves it plenty of
		     slack now, so only a much taller player bar would need it raised.

		     A video gets its own budget, and a wider cap to spend it in. 16:9 in the square's width
		     leaves half the height empty, so --vid is the width that spends the same leftover height
		     instead: height * 16 / 9, capped by the column (max-width can only shrink `w-full`). The
		     80rem cap exists to stop a square drifting into an empty half, which a video this wide
		     never does. -->
		<div
			class="relative flex w-full gap-6 xl:gap-10 {showVideo() ? 'max-w-[100rem]' : 'max-w-[80rem]'}"
			style="--art:calc(min(100%,100vh - 11rem) * 0.75); --vid:calc((100vh - 11rem) * 0.85 * 16 / 9)"
		>
			{#if !big}
				<!-- Centred against the full height of the column on the right. Below md there isn't
				     room for both columns, and the queue wins. Untabbed there is no second column, so
				     the artwork is the whole view at every width. -->
				<div
					class="min-w-0 flex-1 items-center justify-center {tabbed ? 'hidden md:flex' : 'flex'}"
				>
					<!-- A div, not a button: the video-mode toggle has to be a sibling of the play/pause
					     button rather than nested inside it (nested buttons are invalid HTML and the
					     inner one never reliably gets the click). -->
					<div
						bind:this={picBox}
						class="relative w-full {showVideo() ? 'max-w-[var(--vid)]' : 'max-w-[var(--art)]'}"
						onwheel={onWheel}
						data-np-keep
						data-ctx
					>
						{#if volFlash}{@render volPlate()}{/if}
						{@render picture()}
						{#if currentSong}
							<TrackMenu
								song={currentSong}
								linksOnly
								playlistId={playback.queue.sourceId}
								queueIndex={playback.queue.currentIndex}
								onAdd={() => openAddToPlaylist(currentSong!)}
								triggerClass="absolute right-3 bottom-3 z-10 flex h-8 w-8 items-center justify-center rounded-full bg-background/90 text-foreground opacity-0 shadow-md transition hover:bg-background hover:shown focus-visible:shown cursor-pointer"
							/>
						{/if}
						<!-- On plates, since they sit over whatever frame happens to be showing. -->
						<div class="absolute right-3 top-3 z-10 flex gap-1.5">
							{#if canSwitch()}
								<!-- Both directions, or there is no way back to the video. -->
								<button
									type="button"
									onclick={() => pickVersion(!videoSide())}
									aria-label={showVideo() ? t('a11y.show_artwork') : t('a11y.show_video')}
									class="cursor-pointer rounded-md bg-black/40 p-1.5 text-white/70 transition-colors hover:text-white"
								>
									<!-- icon swap via altIcon/showAlt: `icon` is frozen at mount -->
									<HugeiconsIcon
										icon={Video01Icon}
										altIcon={VideoOffIcon}
										showAlt={showVideo()}
										class="h-4 w-4"
									/>
								</button>
							{/if}
							{#if showVideo()}
								<VideoQuality
									class="rounded-md bg-black/40 px-2 py-1 text-white/70 hover:text-white"
								/>
								<button
									type="button"
									onclick={openFloat}
									aria-label={t('player.float')}
									title={t('player.float')}
									class="cursor-pointer rounded-md bg-black/40 p-1.5 text-white/70 transition-colors hover:text-white"
								>
									<HugeiconsIcon icon={PictureInPictureOnIcon} class="h-4 w-4" />
								</button>
								<!-- Opens theater straight into cinema, like the new layout's button. -->
								<button
									type="button"
									onclick={() => {
										video.cinema = true;
										ui.theaterOpen = true;
									}}
									aria-label={t('player.fullscreen_video')}
									title="{t('player.fullscreen_video')} (F)"
									class="cursor-pointer rounded-md bg-black/40 p-1.5 text-white/70 transition-colors hover:text-white"
								>
									<HugeiconsIcon icon={FullScreenIcon} class="h-4 w-4" />
								</button>
							{/if}
						</div>
					</div>
				</div>
			{/if}
			{#if tabbed}{@render tabs()}{/if}
		</div>
	{/if}
</div>
