<script lang="ts">
	import { pageTop, topMark } from '$lib/topglass.svelte';
	import './layout.css';
	import favicon from '$lib/assets/favicon.png';
	import { ModeWatcher, mode } from 'mode-watcher';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		CheckmarkCircle02Icon,
		AlertCircleIcon,
		InformationCircleIcon,
		Cancel01Icon
	} from '@hugeicons/core-free-icons';
	import { browser } from '$app/environment';
	import { afterNavigate } from '$app/navigation';
	import { page } from '$app/state';
	import { cancelRestore, restoreTo } from '$lib/scrollrestore';
	import { onMount, untrack } from 'svelte';
	import { getCurrentWindow } from '@tauri-apps/api/window';
	import { fly } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import {
		appearance,
		applyArtworkAccent,
		prewarmArtworkAccent,
		refreshArtworkAccent,
		initTheme
	} from '$lib/theme.svelte';
	import { loadAppIcon } from '$lib/appicon.svelte';
	import { thumb } from '$lib/thumb';
	import { t } from '$lib/i18n.svelte';
	import { aheadOf } from '$lib/ahead';
	import { blockForeignDrag, blockStrayDrag, dragScroll } from '$lib/dnd';
	import { notePress, skipSelectClick, suppressNative } from '$lib/menu';
	import Sidebar from '$lib/components/Sidebar.svelte';
	import Titlebar from '$lib/components/Titlebar.svelte';
	import ResizeBorders from '$lib/components/ResizeBorders.svelte';
	import PlayerBar from '$lib/components/PlayerBar.svelte';
	import QueuePanel from '$lib/components/QueuePanel.svelte';
	import LyricsPanel from '$lib/components/LyricsPanel.svelte';
	import AddToPlaylist from '$lib/components/AddToPlaylist.svelte';
	import FloatVideo from '$lib/components/FloatVideo.svelte';
	import NewPlaylistDialog from '$lib/components/NewPlaylistDialog.svelte';
	import SettingsDialog from '$lib/components/SettingsDialog.svelte';
	import TempoPitchDialog from '$lib/components/TempoPitchDialog.svelte';
	import DislikeDialog from '$lib/components/DislikeDialog.svelte';
	import ShareDialog from '$lib/components/ShareDialog.svelte';
	import OwnDetailsDialog from '$lib/components/OwnDetailsDialog.svelte';
	import ShareAura from '$lib/components/ShareAura.svelte';
	import DownloadDialog from '$lib/components/DownloadDialog.svelte';
	import ChannelPicker from '$lib/components/ChannelPicker.svelte';
	import ShuffleMemoryDialog from '$lib/components/discover/ShuffleMemoryDialog.svelte';
	import LinkDialog from '$lib/components/LinkDialog.svelte';
	import ImportDialog from '$lib/components/ImportDialog.svelte';
	import KaraokeSetupDialog from '$lib/components/KaraokeSetupDialog.svelte';
	import { handleImportDrop, initImport } from '$lib/import.svelte';
	import { initCloud } from '$lib/cloud.svelte';
	import { initBackup } from '$lib/backup.svelte';
	import RemoteBar from '$lib/components/RemoteBar.svelte';
	import { devices, initDevices } from '$lib/devices.svelte';
	import MiniPlayer from '$lib/components/MiniPlayer.svelte';
	import NowPlaying from '$lib/components/NowPlaying.svelte';
	import TheaterMode from '$lib/components/TheaterMode.svelte';
	import WrappedStory from '$lib/components/WrappedStory.svelte';
	import SignInScreen from '$lib/components/SignInScreen.svelte';
	import { isGuest } from '$lib/guest';
	import LicenseScreen from '$lib/components/LicenseScreen.svelte';
	import AuraLoader from '$lib/components/AuraLoader.svelte';
	import { initLicense, license } from '$lib/license.svelte';
	import VideoSurface from '$lib/components/VideoSurface.svelte';
	import CommandPalette from '$lib/components/CommandPalette.svelte';
	import KeyboardShortcuts from '$lib/components/KeyboardShortcuts.svelte';
	import { Button } from '$lib/components/ui/button';
	import { auth, initApp, np, pageCover, playback, prefs, toast, ui } from '$lib/player.svelte';
	import { diagnostics, noteSoftLike } from '$lib/api';
	import { copyText } from '$lib/clipboard';
	import { rescueCovers } from '$lib/coverrescue';
	import { sharpFrames } from '$lib/sharpframes';
	import { video } from '$lib/video.svelte';
	import { initWin, windowCorners } from '$lib/win.svelte';
	import { initZoom } from '$lib/zoom.svelte';
	import { initShortcuts } from '$lib/shortcuts';
	import { initErrorLog } from '$lib/errlog';
	import { loadNews, news } from '$lib/news.svelte';
	import GuestAfterUpdate from '$lib/components/GuestAfterUpdate.svelte';
	import NewsDialog from '$lib/components/NewsDialog.svelte';
	import CloseDialog from '$lib/components/CloseDialog.svelte';
	import LyricShareDialog from '$lib/components/LyricShareDialog.svelte';
	import RescueDialog from '$lib/components/RescueDialog.svelte';
	import StillListeningDialog from '$lib/components/StillListeningDialog.svelte';
	import { startOffline } from '$lib/offline.svelte';
	import UpdateCopyDialog from '$lib/components/UpdateCopyDialog.svelte';
	import NewsList from '$lib/components/NewsList.svelte';
	import { liquid } from '$lib/liquid';
	import {
		updateState,
		availableMessage,
		installUpdate,
		openDownloadPage,
		dismissUpdate,
		installLabel,
		startUpdateChecks
	} from '$lib/updater.svelte';

	// SvelteKit's `snapshot` keys a saved scroll to the *history entry*: two visits to the same URL
	// each restore the position they left at, where a URL→scroll Map would collapse both onto the
	// last save. Kit 2.69 reads `.snapshot` off the bound component *instance* (the generated
	// root.svelte does `bind:this`), so it must be exported from this script, not the module. This
	// covers every route that scrolls `<main>` (`$lib/scrollrestore`); /playlist/[id] scrolls its
	// own container and exports a snapshot of its own.
	let scroller = $state<HTMLElement | null>(null);
	/** Scroll offsets inside the page while it is out of rendering (below). */
	let parked: [Element, number, number][] | null = null;
	export const snapshot = {
		capture: () =>
			scroller ? (parked?.find(([el]) => el === scroller)?.[1] ?? scroller.scrollTop) : null,
		restore: (y: unknown) => {
			if (!scroller || typeof y !== 'number') return;
			restoreTo(scroller, y);
		}
	};
	// The page under the player view or theater is out of rendering while one of them covers it.
	// Left in, it paid for every restyle nobody could see: a song change restyles the document, and
	// with Home under the player view it took twice the main-thread time it does without
	// (docs/UI-PERFORMANCE.md), which is what showed up as a hitch in a game on another monitor.
	// display:none forgets every scroll offset inside, so the scrolled elements are parked and put
	// back. Both views close on navigation; `snapshot.capture` reads the parked offset all the same.
	// The scrolled ones are noted as they scroll: asking every element of the page where it stands
	// was 10 ms of the player view's opening on a full Home (6 000 elements, 1x, Chromium).
	const scrolled = new Set<Element>();
	const noteScroll = (e: Event) => {
		const el = e.target as Element;
		if (scrolled.has(el)) return;
		for (const old of scrolled) if (!old.isConnected) scrolled.delete(old);
		scrolled.add(el);
	};
	$effect(() => {
		const covered = pageCover.player || pageCover.theater || pageCover.recap;
		untrack(() => {
			const main = scroller;
			if (!main || covered === (parked !== null)) return;
			if (covered) {
				parked = [...scrolled]
					.filter((el) => main.contains(el) && (el.scrollTop || el.scrollLeft))
					.map((el) => [el, el.scrollTop, el.scrollLeft]);
				main.style.display = 'none';
			} else {
				main.style.display = '';
				for (const [el, top, left] of parked!) {
					el.scrollTop = top;
					el.scrollLeft = left;
				}
				parked = null;
			}
		});
	});
	// Tab is moving the focus, until the pointer moves: what `on-hover` (layout.css) goes by.
	$effect(() => {
		const root = document.documentElement;
		const keys = (e: KeyboardEvent) => {
			if (e.key === 'Tab') root.toggleAttribute('data-keys', true);
		};
		// Scrolling under a resting pointer sends moves too, of nothing.
		const pointer = (e: PointerEvent) => {
			if (e.movementX || e.movementY) root.removeAttribute('data-keys');
		};
		addEventListener('keydown', keys, { capture: true });
		addEventListener('pointermove', pointer, { capture: true, passive: true });
		return () => {
			removeEventListener('keydown', keys, { capture: true });
			removeEventListener('pointermove', pointer, { capture: true });
		};
	});
	afterNavigate((nav) => {
		if (!scroller || !nav.to) return;
		// Kit invokes snapshot.restore after afterNavigate on its own, so back/forward needs
		// nothing here. Direct navigation (a link, the sidebar, a fresh history entry) starts at
		// the top instead.
		if (nav.type === 'popstate') return;
		// A direct navigation mid-restore must kill the settle loop — a link clicked while the
		// previous page's restore was still re-applying would otherwise keep writing y beneath it.
		cancelRestore();
		scroller.scrollTop = 0;
	});

	let { children } = $props();
	// Queue and lyrics toggle independently and both float over the page rather than docking into
	// it — two docked columns squeezed the content down to an unusable strip. At lg+ they sit side
	// by side over the content; narrower, they stack (see QueuePanel / LyricsPanel).
	let queueOpen = $state(false);
	let lyricsOpen = $state(false);
	// Two ways the now-playing view and these panels can divide the same two buttons, picked in
	// settings (#62). Tabbed (the default): the view carries queue and lyrics itself, so the panels
	// step aside for it and the bar's buttons switch its tabs. Off: these are the only owner, the
	// buttons always mean the panels, and the panels float over that view like they float over a
	// page, so opening it costs you nothing you had open.
	const tabbed = $derived(np.open && appearance.tabbedPlayer);
	// Stepping aside hides the panels without closing them, so closing the view brings back
	// whatever was open before it (#365).
	const showQueue = $derived(queueOpen && !tabbed);
	const showLyrics = $derived(lyricsOpen && !tabbed);
	// Opening the lyrics of a song says something about it. The moment they open, not lyrics left
	// open while the songs change.
	const readingLyrics = $derived(showLyrics || (tabbed && np.open && np.tab === 'lyrics'));
	$effect(() => {
		if (!readingLyrics) return;
		const id = untrack(() => playback.now?.videoId);
		if (id) void noteSoftLike(id, 'lyrics');
	});
	// "Adapt colors to artwork": re-run on every track change and on the toggle itself. The 120px
	// cover is the one the player bar has already loaded, so this costs no extra request. A Matugen
	// palette owns every colour while it's on, so the artwork stands down.
	const artworkTint = $derived(appearance.artworkAccent && !appearance.matugen);
	$effect(() => {
		applyArtworkAccent(artworkTint ? thumb(playback.now?.thumbnail, 120) : null);
	});
	// The accent is banded against the active theme (a cover's colour that reads on a light page is
	// mud on a dark one, #137), so flipping light/dark has to re-derive it from the same cover.
	$effect(() => {
		refreshArtworkAccent(mode.current === 'dark');
	});
	// Same colour, one track early. Reading it off the queue instead of the track change means the
	// palette starts moving on the frame the artwork swaps, not after a fetch and a decode.
	$effect(() => {
		if (!artworkTint) return;
		const q = playback.queue;
		prewarmArtworkAccent(thumb(q.items[q.currentIndex + 1]?.thumbnail, 120));
	});

	// The recovery notice's copy button (#807): the same report as Settings > About. The reload
	// kept the Rust process, so the log in it still holds the crash or the hang.
	let recoveryCopy = $state<'idle' | 'busy' | 'copied'>('idle');
	async function copyRecoveryDiagnostics() {
		recoveryCopy = 'busy';
		try {
			await copyText(await diagnostics());
			recoveryCopy = 'copied';
			setTimeout(() => (recoveryCopy = 'idle'), 2500);
		} catch (e) {
			recoveryCopy = 'idle';
			toast.error(String(e));
		}
	}

	// The mini player runs this same SPA in a second window (Rust `mini.rs`), so the window label is
	// what tells the two apart: `mini` gets the widget instead of the app chrome, and none of the
	// routes below it are ever rendered. Constant for the window's lifetime.
	const isMini = browser && getCurrentWindow().label === 'mini';

	// Without a license the app is the license screen: no page, player or dialog behind it. Rust
	// refuses to play on its own (license.rs), so this is only about what is on screen.
	const unlicensed = $derived(!license.status?.entitled);
	// Then a Google account, which nobody uses Aura without (AppState::may_play). A guest is let in
	// on the owner's (guest.rs). A stored session is enough: being offline locks nobody out.
	const signedOut = $derived(
		!isGuest && (!auth.account?.signedIn || !!auth.account.selectionRequired)
	);
	const locked = $derived(unlicensed || signedOut);
	$effect(() => {
		if (locked) ui.theaterOpen = false;
	});

	// The player view is about this computer's song, and the bar below is what closes it.
	$effect(() => {
		if (devices.status?.remote) np.open = false;
	});

	// Apply the saved accent color before the first paint (ssr=false → nothing renders until now).
	if (browser) initTheme();
	// The custom app icon (#173) is a file on disk, so the titlebar has to ask Rust for it.
	if (browser) loadAppIcon();

	onMount(rescueCovers);
	onMount(sharpFrames);
	// Wire the Tauri event bridge once for the whole app; teardown on destroy. Check for an update
	// on every app open (silent unless one exists).
	onMount(() => {
		// Before the mini-window bail-out: both windows run this SPA and both can throw.
		initErrorLog();
		if (isMini) {
			// The widget gets the transport keys too. No zoom: it is a fixed-size card.
			const teardownMiniApp = initApp(true);
			const teardownMiniKeys = initShortcuts(true);
			return () => {
				teardownMiniApp();
				teardownMiniKeys();
			};
		}
		// First: it reveals the window (see initWin).
		const teardownWin = initWin();
		const teardownOffline = startOffline();
		const teardownUpdates = startUpdateChecks();
		void loadNews();
		const teardownLicense = initLicense();
		const teardownDevices = initDevices();
		const teardownApp = initApp();
		const teardownZoom = initZoom();
		const teardownShortcuts = initShortcuts();
		initImport();
		const teardownCloud = initCloud();
		const teardownBackup = initBackup();
		return () => {
			teardownOffline();
			teardownUpdates();
			teardownCloud();
			teardownBackup();
			teardownLicense();
			teardownDevices();
			teardownApp();
			teardownWin();
			teardownZoom();
			teardownShortcuts();
		};
	});
</script>

<!-- oncontextmenu: the app's own menus handle their right-click and stop the event, so anything
     that reaches the window is a place where WebKit would have offered back / reload / inspect.
     Text fields and selections keep the native menu (see `suppressNative`). A click that ends a
     drag-select reaches nothing (`skipSelectClick`, #262). -->
<!-- A Spotify export, CSV or link dropped anywhere opens the import (#375); anything else foreign is
     refused as before. -->
<svelte:window
	ondragstartcapture={blockStrayDrag}
	ondragover={blockForeignDrag}
	ondrop={(e) => handleImportDrop(e) || blockForeignDrag(e)}
	oncontextmenu={suppressNative}
	onpointerdowncapture={notePress}
	onclickcapture={skipSelectClick}
/>

<svelte:head><link rel="icon" href={favicon} /></svelte:head>
<!-- The key is the package's default, named because webprefs.ts carries it. -->
<ModeWatcher modeStorageKey="mode-watcher-mode" />

<!-- The mini player is the whole window when it is the window: no titlebar, no sidebar, no routes,
     and no toasts (a banner would cover most of a 560x180 widget). -->
{#if isMini}
	<MiniPlayer />
{:else}
	<!-- The window itself is transparent; this root paints the background and, when not maximized,
	     rounds the corners (the compositor can't round an undecorated window for us on Linux).
	     Theater mode counts as maximized here: it is fullscreen, and rounding it clips the corners
	     of a view that is meant to reach every edge (#139). With a system frame (win.chrome), or on
	     Windows 11, the compositor rounds for us, so ours would only fight it (#504).
	     Invisible while theater mode shows mpv's picture: theater is transparent over the hole, and
	     the titlebar, sidebar or player bar under it would paint over the video. -->
	<div
		data-app-shell
		data-video-hole={video.hole ? '' : undefined}
		data-scrolled={pageTop.scrolled ? '' : undefined}
		data-has-bar={playback.now ? '' : undefined}
		data-rail-wide={ui.sidebarCollapsed ? undefined : ''}
		class="relative flex h-screen flex-col overflow-hidden text-foreground [--rail:4rem] {ui.sidebarCollapsed
			? ''
			: 'lg:[--rail:15rem]'} {video.hole
			? ''
			: 'bg-background'} {windowCorners()} {(ui.theaterOpen && video.hole) || ui.float
			? 'invisible'
			: ''}"
		style={ui.float ? `position:fixed;top:0;left:0;width:${ui.float.w}px;height:${ui.float.h}px` : undefined}
	>
		{#if video.hole && !ui.float}
			<!-- Linux: mpv draws the music video underneath the page (nativevideo.rs), so the page
			     paints its background everywhere except the picture's box: a spread shadow, not a
			     blur, so it costs one static paint. At -z-10 it sits under everything else, and the
			     root's own background and <main> step aside while it is up (both paint the box). -->
			<div
				aria-hidden="true"
				class="pointer-events-none visible absolute -z-10 rounded-2xl"
				style="left:{video.hole.x}px;top:{video.hole.y}px;width:{video.hole.w}px;height:{video.hole
					.h}px;box-shadow:0 0 0 100vmax var(--background)"
			></div>
		{/if}
		<ResizeBorders />
		<Titlebar bare={locked} />
		{#if locked}
			{#if license.status && unlicensed}
				<LicenseScreen />
			{:else if license.status && auth.account}
				<SignInScreen />
			{:else}
				<div class="flex flex-1 items-center justify-center"><AuraLoader /></div>
			{/if}
		{:else}
		<!-- relative: the queue and lyrics panels are absolute overlays inside it (see QueuePanel). -->
		<div data-app-body class="relative flex min-h-0 flex-1" {@attach aheadOf}>
			<Sidebar />
			<!-- dragScroll: dragging a card up to home's Shortcuts grid has to be possible from anywhere in
			     the feed, so aiming at the top edge scrolls this container while the drag is in flight. -->
			<main
				data-app-main
				class="min-w-0 flex-1 overflow-y-auto {video.hole ? 'invisible' : ''}"
				bind:this={scroller}
				onscrollcapture={noteScroll}
				{@attach dragScroll}
			>
				<div class="top-mark" {@attach topMark}></div>
				<!-- Remount the current page on sign-in/out so it refetches with the new account, and on
				     a refresh (titlebar button / F5), which drops the browse cache first. -->
				{#key `${auth.epoch}:${ui.epoch}`}
					{@render children()}
				{/key}
			</main>
			<!-- Always mounted, unlike the player view below it: it owns the one <video> element, which
			     has to keep playing while the view is closed. It renders nothing but a zero-sized
			     parking container until the view borrows the picture. Not on Linux, where mpv draws the
			     picture itself (prefs.nativeVideo). -->
			{#if !prefs.nativeVideo}<VideoSurface />{/if}
			{#if np.open && playback.now}<NowPlaying
					queueOpen={showQueue}
					lyricsOpen={showLyrics}
					onLyrics={() => (lyricsOpen = true)}
				/>{/if}
			<!-- Lyrics before queue: side by side over the page, lyrics on the left, queue on the right. -->
			{#if showLyrics}<LyricsPanel onClose={() => (lyricsOpen = false)} queueOpen={showQueue} />{/if}
			{#if showQueue}<QueuePanel onClose={() => (queueOpen = false)} />{/if}
			{#if license.open}
				<div class="absolute inset-0 z-40 flex flex-col">
					<LicenseScreen onClose={() => (license.open = false)} />
				</div>
			{/if}
		</div>
		{#if devices.status?.remote}
			<div class="relative z-20"><RemoteBar remote={devices.status.remote} /></div>
		{:else if playback.now}
			<!-- Slides up from its own height on first play; leaves instantly (bar removal is rare).
			     z-20 on the wrapper, not the bar: the intro's transform makes this a stacking context,
			     so a z on the footer inside would be trapped under it. The now-playing view is z-20 and
			     earlier in the DOM, which is what puts it behind the bar as it slides in and out. -->
			<div data-player-dock class="relative z-20" in:fly={{ y: 64, duration: 250, easing: cubicOut }}>
				<PlayerBar
					onToggleQueue={() => (tabbed ? (np.tab = 'queue') : (queueOpen = !queueOpen))}
					queueOpen={tabbed ? np.tab === 'queue' : queueOpen}
					onToggleLyrics={() => (tabbed ? (np.tab = 'lyrics') : (lyricsOpen = !lyricsOpen))}
					lyricsOpen={tabbed ? np.tab === 'lyrics' : lyricsOpen}
				/>
			</div>
		{/if}
		{/if}
	</div>

	<!-- Theater mode covers everything, titlebar included, and puts the window in fullscreen for as
	     long as it is mounted. Nothing playing means nothing to show, and that guard is also what
	     closes it (and leaves fullscreen) when the queue runs out. -->
	<!-- Choosing the channel is part of signing in, so it opens over that screen too. -->
	{#if !unlicensed}<ChannelPicker />{/if}
	{#if !locked}
	{#if ui.float}<FloatVideo />{:else if ui.theaterOpen && playback.now}<TheaterMode />{/if}
	{#if ui.wrappedStory}<WrappedStory story={ui.wrappedStory} />{/if}

	<CommandPalette />
	<KeyboardShortcuts />
	<AddToPlaylist />
	<NewPlaylistDialog />
	<ShareDialog />
	<OwnDetailsDialog />
	{#if ui.shareAura}<ShareAura />{/if}
	<DownloadDialog />
	<DislikeDialog />
	<SettingsDialog />
	<TempoPitchDialog bind:open={ui.tempoPitchOpen} />
	<LinkDialog />
	<ShuffleMemoryDialog />
	<ImportDialog />
	<KaraokeSetupDialog />
	{/if}

	<!-- The notification banners below run at z-[100]. Dialogs and menus sit at z-50 and portal to
	     <body>, so a z-50 banner loses the tie on DOM order and hides behind an open modal. A banner
	     with buttons also needs pointer-events-auto: an open dialog sets `pointer-events: none` on
	     <body>, so without it the banner shows above the modal but its buttons can't be clicked.
	     All are centred by a full-width flex row, never left-1/2 + -translate-x-1/2: an odd width
	     makes that a half-pixel offset and WebKitGTK resamples the layer, so the text goes soft
	     (the dialog fix in #75). Each has its own height so they can show together: update at
	     bottom-24, toast at bottom-40, recovery at bottom-56. -->
	<!-- The page was reloaded after its web process crashed or hung (#807). Never silent: it stays
	     until closed. Above theater mode (z-40) too, since that covers the whole window. -->
	{#if ui.webRecovery}
		<div
			transition:fly={{ y: 16, duration: 220, easing: cubicOut }}
			class="pointer-events-none fixed inset-x-0 bottom-56 z-[100] flex justify-center px-4"
		>
			<div
				role="alert"
				data-glass
				{@attach liquid}
				class="pointer-events-auto flex items-center gap-3 rounded-lg border bg-card px-4 py-2 text-sm shadow-lg"
			>
				<HugeiconsIcon icon={AlertCircleIcon} class="h-4 w-4 shrink-0 text-muted-foreground" />
				<span class="min-w-0">
					{ui.webRecovery.reason === 'unresponsive'
						? t('recovery.unresponsive')
						: t('recovery.crashed')}
				</span>
				<Button
					size="sm"
					variant="outline"
					class="shrink-0"
					disabled={recoveryCopy === 'busy'}
					onclick={copyRecoveryDiagnostics}
				>
					{recoveryCopy === 'copied'
						? t('settings.about.diagnostics_copied')
						: t('settings.about.diagnostics')}
				</Button>
				<Button
					variant="ghost"
					size="icon-sm"
					class="-mr-2 shrink-0 text-muted-foreground hover:text-foreground"
					aria-label={t('common.close')}
					onclick={() => (ui.webRecovery = null)}
				>
					<HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
				</Button>
			</div>
		</div>
	{/if}

	<!-- Settings > About has the same button, and the banner would sit on top of the dialog. -->
	{#if updateState.available && !ui.settingsOpen}
		<div
			transition:fly={{ y: 16, duration: 220, easing: cubicOut }}
			class="pointer-events-none fixed inset-x-0 bottom-(--above-bar) z-[100] flex justify-center px-4"
		>
			<div
				data-glass
				{@attach liquid}
				class="pointer-events-auto grid max-w-xl gap-2 rounded-lg border bg-card px-4 py-2 text-sm shadow-lg"
			>
				<div class="flex items-center gap-3">
					<span class="min-w-0 flex-1 font-medium">{availableMessage(updateState.available)}</span>
					{#if updateState.canInstall}
						<Button size="sm" class="shrink-0" onclick={installUpdate} disabled={updateState.installing || updateState.copying}>
							{installLabel()}
						</Button>
					{:else}
						<!-- Packaged build (.rpm, AUR): the updater can only rewrite an AppImage, so send them
						     to the releases page and let their package manager do it. -->
						<Button size="sm" class="shrink-0" onclick={openDownloadPage} disabled={updateState.copying}>
							{updateState.copying ? installLabel() : t('settings.about.download_page')}
						</Button>
					{/if}
					{#if !updateState.installing && !updateState.copying}
						<Button
							variant="ghost"
							size="icon-sm"
							class="-mr-2 shrink-0 text-muted-foreground hover:text-foreground"
							aria-label={t('common.close')}
							onclick={dismissUpdate}
						>
							<HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
						</Button>
					{/if}
				</div>
				{#if updateState.available.news.length}
					<!-- The fade says there is more below; the padding lets the last line scroll clear of it. -->
					<div class="max-h-48 overflow-y-auto mask-b-from-85% pr-2 pb-6">
						<NewsList items={updateState.available.news} />
					</div>
				{/if}
			</div>
		</div>
	{/if}

	{#if !locked}
		{#if news.asGuest}<GuestAfterUpdate />{:else}<NewsDialog />{/if}
	{/if}
	<UpdateCopyDialog />
	<CloseDialog />
	<RescueDialog />
	<LyricShareDialog />
	<StillListeningDialog />

	{#if ui.toast}
		{@const t = ui.toast}
		<div
			transition:fly={{ y: 16, duration: 220, easing: cubicOut }}
			class="pointer-events-none fixed inset-x-0 bottom-40 z-[100] flex justify-center px-4"
		>
			<div
				data-glass
				{@attach liquid}
				class="pointer-events-auto flex items-center gap-2 rounded-lg border bg-card px-4 py-2 text-sm shadow-lg"
			>
				<!-- Three branches instead of a ternary on `icon`: HugeiconsIcon freezes `icon` at mount, so a
				     new toast replacing a visible one would keep the old glyph. -->
				{#if t.kind === 'success'}
					<HugeiconsIcon icon={CheckmarkCircle02Icon} class="h-4 w-4 shrink-0 text-primary" />
				{:else if t.kind === 'error'}
					<HugeiconsIcon icon={AlertCircleIcon} class="h-4 w-4 shrink-0 text-destructive" />
				{:else}
					<HugeiconsIcon
						icon={InformationCircleIcon}
						class="h-4 w-4 shrink-0 text-muted-foreground"
					/>
				{/if}
				{t.msg}
				{#if t.action}
					{@const action = t.action}
					<Button
						size="sm"
						variant="outline"
						class="-my-1 ml-1 h-7"
						onclick={() => {
							ui.toast = null;
							action.run();
						}}
					>
						{action.label}
					</Button>
				{/if}
			</div>
		</div>
	{/if}
{/if}
