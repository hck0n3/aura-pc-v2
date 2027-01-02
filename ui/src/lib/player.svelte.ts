// Shared reactive app state (playback + auth), set up ONCE by the root layout. Components import
// `playback`/`auth` and read them reactively; the Rust side drives them via Tauri events.
// context/11 UI contract — this module only calls commands / subscribes to events.
import { setWebPref } from './webprefs';
import { browser } from '$app/environment';
import * as api from './api';
import type {
	Account,
	AccountIdentity,
	BrowseItem,
	NowPlaying,
	QueueState,
	Rating,
	SongItem,
	WebRecovery
} from './api';
import { askDislike, isHidden, loadHidden, noticeText } from './hidden.svelte';
import { clearCached, invalidateCached, LIBRARY_SONGS_KEY, noteFollowed } from './pagecache';
import { forgetPages } from './pagekeep';
import { forgetAhead } from './ahead';
import * as pl from './personal';
import type { Personal } from './personal';
import type { Story } from './wrapped';
import { appearance } from './theme.svelte';
import { currentLocale, pushLocaleToRust, t } from './i18n.svelte';
import { friendlyNetError, isUnreachable, needsAccount } from './neterr';
import { whenBackOnline } from './reconnect';
import { parseScrobbleConfig } from './scrobble';
import { shuffleProgress } from './shufflememory';
import { opensForVideo } from './autoopen';

export const playback = $state({
	now: null as NowPlaying | null,
	/** The song pressed, until it is `now`. The one before keeps sounding meanwhile. */
	opening: null as api.OpeningTrack | null,
	queue: { items: [], currentIndex: 0 } as QueueState,
	paused: false,
	position: 0,
	/** `performance.now()` when `position` last arrived. Ticks land at ~4 Hz, so `position` on its
	 *  own is a sample up to 250 ms old; anything that has to line up with the audio *right now*
	 *  (the player view's music video) extrapolates from this instead of trusting it directly. */
	positionAt: 0,
	duration: 0,
	volume: 100,
	// Session effects, seeded from the backend and mirrored between windows. Never persisted.
	speed: 1,
	semitones: 0,
	// Session-only: mpv starts without it every launch.
	karaoke: false,
	reverb: { ...api.DEFAULT_REVERB },
	// Rating of the current track — seeded from its real `likeStatus` on each change, then
	// optimistic on toggle. Owned here rather than in `ratings` below because the mini player is a
	// separate webview with its own module instance: the backend reseed is what keeps them agreeing.
	rating: 'indifferent' as Rating
});

/**
 * The full-window now-playing view (NowPlaying.svelte): big artwork, plus the Queue/Lyrics tabs.
 * It lives here rather than in the layout because starting something playing can open it (a
 * setting, off by default), and every "play this" path already goes through this module. The open has to happen at the click: a
 * gapless advance looks exactly like a user play from the `now-playing` event alone.
 * `titled`: the view writes the song's name large, so the player bar need not repeat it.
 */
export const np = $state({
	open: false,
	tab: 'queue' as 'queue' | 'lyrics',
	titled: false
});

/** Which views are fully over the routed page: set once a view's fly or fade in is done, cleared
 *  when its way out starts. While either holds, the layout takes the page out of rendering. */
export const pageCover = $state({ player: false, theater: false, recap: false });

export const karaokeStatus = $state({
	state: 'off' as 'off' | 'needs-model' | 'preparing' | 'ready' | 'error' | 'too-long',
	progress: undefined as number | undefined,
	code: undefined as api.KaraokeErrorCode | undefined
});

export const karaokeQueue = $state<{ slots: api.KaraokeQueueSlot[] }>({ slots: [] });

export type KaraokeTrackState = {
	state: 'off' | 'needs-model' | 'preparing' | 'ready' | 'error' | 'too-long';
	progress?: number;
	code?: api.KaraokeErrorCode | undefined;
	/** Seconds until this track is ready, from how fast its progress has been moving. */
	etaSecs?: number;
};

const karaokeByTrack = $state<Record<string, KaraokeTrackState>>({});

/** Tracks whose instrumental is already playing while the rest of it is still being made
 *  (`karaoke-streaming`): for the listener the vocals are gone, so they read as ready. */
const karaokeStreaming = $state<Record<string, boolean>>({});

/** Where each preparing track's clock started: the first progress we saw, and when. Not state:
 *  only the estimate it produces is shown. */
const karaokeEtaStart: Record<string, { at: number; progress: number; last: number }> = {};

/** The estimate needs a few percent of movement before it means anything; earlier than that it
 *  swings between "1 minute" and "20 minutes". */
function karaokeEta(videoId: string, progress: number | undefined): number | undefined {
	if (progress === undefined) return undefined;
	const now = Date.now();
	const start = karaokeEtaStart[videoId];
	// A restarted job (switched quality, retried, or cancelled and wanted again, which sends no
	// event of its own) counts from zero again. Progress arrives once per chunk: about 2 s apart on
	// Light and 6 s on Best on a CPU, so a 30 s silence means the job stopped in between.
	if (!start || progress < start.progress || now - start.last > 30_000) {
		karaokeEtaStart[videoId] = { at: now, progress, last: now };
		return undefined;
	}
	start.last = now;
	const moved = progress - start.progress;
	if (moved < 0.03) return undefined;
	return (((now - start.at) / 1000) * (1 - progress)) / moved;
}

/** One track's karaoke state, for the panel's rows. Reactive when read inside `$derived`. */
export function karaokeTrack(videoId: string | undefined): KaraokeTrackState | undefined {
	return videoId ? karaokeByTrack[videoId] : undefined;
}

function syncKaraokeStatus() {
	const id = playback.now?.videoId;
	const entry = id ? karaokeByTrack[id] : undefined;
	if (id && karaokeStreaming[id] && (!entry || entry.state === 'preparing')) {
		karaokeStatus.state = 'ready';
		karaokeStatus.progress = undefined;
		karaokeStatus.code = undefined;
	} else if (entry) {
		karaokeStatus.state = entry.state;
		karaokeStatus.progress = entry.progress;
		karaokeStatus.code = entry.code;
	} else {
		karaokeStatus.state = playback.karaoke ? 'preparing' : 'off';
		karaokeStatus.progress = undefined;
		karaokeStatus.code = undefined;
	}
}

function hasKaraokeError(): boolean {
	return karaokeStatus.state === 'error' || Object.values(karaokeByTrack).some((e) => e.state === 'error');
}

export type KaraokeModelState = {
	installed: boolean;
	downloading: boolean;
	downloaded: number;
	total: number;
	error: api.KaraokeModelErrorCode | undefined;
};

export const karaokeModels = $state<Record<api.KaraokeModelId, KaraokeModelState>>({
	light: { installed: false, downloading: false, downloaded: 0, total: 0, error: undefined },
	balanced: { installed: false, downloading: false, downloaded: 0, total: 0, error: undefined },
	best: { installed: false, downloading: false, downloaded: 0, total: 0, error: undefined }
});

export const karaokeSelection = $state<{ model: api.KaraokeModelId }>({ model: 'light' });

/** Re-reads whether each tier is downloaded, and its download size. One failing leaves the others
 *  alone; the download itself reports its own errors. */
export async function refreshKaraokeModels(): Promise<void> {
	await Promise.all(
		(Object.keys(karaokeModels) as api.KaraokeModelId[]).map(async (id) => {
			try {
				const s = await api.karaokeModelStatus(id);
				if (!s) return;
				karaokeModels[id].installed = s.installed;
				karaokeModels[id].downloading = s.downloading;
				karaokeModels[id].total = s.sizeBytes;
			} catch {
				// Advisory.
			}
		})
	);
}

export const karaokeConsent = $state({ open: false, model: 'light' as api.KaraokeModelId, enableAfter: false });

/**
 * Why karaoke can't run here, from the backend's last attempt to start it (`reason` is an en.json
 * `karaoke.unavailable.*` key). Unknown until karaoke is first tried or Settings asks: nothing is
 * probed at launch.
 */
export const karaokeAvailability = $state({
	reason: undefined as api.KaraokeUnavailableReason | undefined,
	processor: undefined as 'gpu' | 'cpu' | undefined,
	device: 'auto' as api.KaraokeDevice,
	gpuSupported: false,
	autoSupported: false
});

export function applyKaraokeStatus(s: api.KaraokeEngineStatus) {
	karaokeAvailability.reason = s.availability === 'unavailable' ? s.reason : undefined;
	karaokeAvailability.processor = s.processor;
	karaokeAvailability.device = s.device;
	karaokeAvailability.gpuSupported = s.gpuSupported;
	karaokeAvailability.autoSupported = s.autoSupported;
}

export async function refreshKaraokeAvailability(): Promise<void> {
	try {
		const s = await api.karaokeEngineStatus();
		applyKaraokeStatus(s);
	} catch {
		// Status is advisory; the toggle itself still reports errors.
	}
}

export async function setKaraokeDevice(device: api.KaraokeDevice): Promise<boolean> {
	const prev = karaokeAvailability.device;
	karaokeAvailability.device = device;
	try {
		await api.karaokeDeviceSet(device);
		const s = await api.karaokeEngineStatus();
		applyKaraokeStatus(s);
		return true;
	} catch {
		karaokeAvailability.device = prev;
		toast.error(t('karaoke.settings.device_failed'));
		return false;
	}
}

function karaokeDownloadErrorCode(e: unknown): api.KaraokeModelErrorCode {
	const s = String(e);
	return s === 'network' || s === 'verify' || s === 'disk' ? s : 'failed';
}

export function confirmKaraokeModelDownload(model?: api.KaraokeModelId) {
	const target = model ?? karaokeConsent.model ?? karaokeSelection.model;
	if (karaokeModels[target]?.installed) {
		karaokeConsent.open = false;
		if (karaokeSelection.model !== target) {
			api.karaokeModelSet(target)
				.then(() => {
					karaokeSelection.model = target;
				})
				.catch((e) => toast.error(String(e)));
		}
		return;
	}
	karaokeModels[target].error = undefined;
	api.karaokeModelDownload(target).catch((e) => {
		const s = String(e);
		if (s !== 'cancelled') {
			const code = karaokeDownloadErrorCode(e);
			karaokeModels[target].error = code;
			toast.error(t(`karaoke.download_error.${code}`));
		}
		karaokeModels[target].downloading = false;
	});
}

export function cancelKaraokeModelDownload() {
	karaokeConsent.open = false;
	api.karaokeModelCancel().catch((e) => {
		toast.error(String(e));
	});
}

export async function deleteKaraokeModel(model: api.KaraokeModelId) {
	try {
		await api.karaokeModelDelete(model);
		toast.success(t('karaoke.settings.deleted'));
	} catch (e) {
		const errStr = String(e);
		if (errStr.includes('in_use')) {
			toast.error(t('karaoke.settings.delete_in_use'));
		} else {
			toast.error(t('karaoke.settings.delete_failed'));
		}
	} finally {
		void refreshKaraokeModels();
	}
}

export function dismissKaraokeConsent() {
	karaokeConsent.open = false;
	karaokeConsent.enableAfter = false;
}

/** Switch the quality tier. One that isn't downloaded yet opens setup for it; once it arrives,
 *  karaoke stays as it was (on stays on, now with the new tier). Settings and the player bar's
 *  panel both come through here. */
export async function chooseKaraokeModel(model: api.KaraokeModelId): Promise<void> {
	if (!karaokeModels[model]?.installed) {
		karaokeConsent.model = model;
		karaokeConsent.enableAfter = playback.karaoke;
		karaokeConsent.open = true;
		return;
	}
	const prev = karaokeSelection.model;
	karaokeSelection.model = model;
	try {
		await api.karaokeModelSet(model);
		applyKaraokeStatus(await api.karaokeEngineStatus());
	} catch {
		karaokeSelection.model = prev;
		toast.error(t('karaoke.error.failed'));
	}
}

export function openKaraokeSettings(): void {
	ui.settingsFocus = 'karaoke';
	ui.settingsOpen = true;
}

export type DjMode = 'off' | 'transition' | 'pro';

/**
 * Backend settings the app has to know outside the settings modal (which holds the rest in its own
 * local state). Hydrated once in `initApp`; the modal writes here too, so a toggle takes effect
 * without a reload.
 */
export const prefs = $state({
	musicVideos: false,
	/** Linux: mpv draws the music video under the page (nativevideo.rs) instead of a `<video>`
	 *  element. Cleared if it turns out there is no GL surface, which hands the picture back. */
	nativeVideo: false,
	/** `ambient_light`: the player view glows with the music video's colours (Ambient.svelte). */
	ambient: false,
	/** `animated_covers`: an album's moving cover plays over the still one (CanvasCover.svelte). */
	animatedCovers: true,
	/** `autoplay`: the queue keeps going with similar songs. Switched from the queue panel as well
	 *  as Settings, so both read it here. */
	autoplay: true,
	/** How songs are mixed: `dj_transition`, `dj_pro` or neither. Never both, and DJ Pro wins when an
	 *  older version left both on. Switched from the player bar and from Settings. */
	dj: 'off' as DjMode,
	/** DJ Pro is only in the betas. Without it, who had it on hears the DJ transition (dj.rs). */
	djPro: false,
	/** The Scrobbling tab's on switch (`lastfm_config.enabled`). The track menu offers "Edit
	 *  scrobble" only while it is on, so a user who paused scrobbling isn't shown it. */
	scrobbling: true,
	/** `share_song_link`: links go out through song.link, which opens them in any service. */
	songLink: true,
	/** `queue_locked`: nothing in the queue is moved or taken out by a slip of the mouse. */
	queueLocked: false,
	/** `pause_search_history`: searches are not remembered. */
	searchPaused: false,
	/** `data_saver`: only the song itself is fetched (saver.rs). */
	dataSaver: false
});

/** Whether songs come with their music video, which data saver leaves out. */
export const showsVideos = () => prefs.musicVideos && !prefs.dataSaver;

export async function setQueueLocked(on: boolean): Promise<void> {
	prefs.queueLocked = on;
	await api.setSetting('queue_locked', on ? 'true' : 'false');
}

/** Rust drops the upcoming autoplay tracks when this goes off, and tops a short queue up when it
 *  comes on, so the queue shows what will actually play. */
export function setAutoplay(on: boolean): void {
	prefs.autoplay = on;
	playback.queue.autoplay = on;
	api.setSetting('autoplay', on ? 'true' : 'false').catch((e) => toast.error(String(e)));
}

/** From the next change of song on: what is playing keeps its sound. One on, the other off. */
export async function setDj(mode: DjMode): Promise<void> {
	const before = prefs.dj;
	prefs.dj = mode;
	try {
		await api.setSetting('dj_pro', mode === 'pro' ? 'true' : 'false');
		await api.setSetting('dj_transition', mode === 'transition' ? 'true' : 'false');
	} catch (e) {
		prefs.dj = before;
		toast.error(String(e));
	}
}

/** Linux: the tracks mpv has the music video for (`video-ready`), so the view knows a picture is
 *  coming rather than showing a black box for a track with none.
 *  ponytail: grows by one short key per music video played, for the session. */
export const videoReady: Record<string, true> = $state({});
/** The quality mpv has each of those in, as a height. */
export const videoHeights: Record<string, number> = $state({});

/** videoId → the in-flight or settled loopback URL for its music video (null when it has none).
 *
 *  It lives here, not in `NowPlaying`, because the layout unmounts that component whenever the
 *  player view is closed. Without this, reopening the view re-runs `video_stream`, which is up to
 *  two `/player` round trips to YouTube that the user sits through every single time. Storing the
 *  promise rather than the value also means the prefetch below and the view's own request are the
 *  same request when they overlap.
 *
 *  ponytail: bounded by insertion order, not use. The Rust side keeps eight too, so anything
 *  evicted here is still a cheap answer there. */
const videoUrls = new Map<string, Promise<string | null>>();

/** Under this, the big player stretches a cover until it looks soft. */
const SMALL_COVER = 500;
const smallAsked = new Set<string>();

/** For a big player's cover, once drawn: one that came out small has a larger one looked for. */
export function coverDrawn(e: Event) {
	const { naturalWidth, naturalHeight } = e.currentTarget as HTMLImageElement;
	const id = playback.now?.videoId;
	if (!id || playback.now?.isEpisode || playback.now?.live || smallAsked.has(id)) return;
	if (!naturalWidth || Math.min(naturalWidth, naturalHeight) >= SMALL_COVER) return;
	smallAsked.add(id);
	api.coverIsSmall(id).catch(() => {});
}

/** The picture ladder YouTube publishes, snapped up so the box is never upscaled, capped at 720
 *  because that is already more than the player view's box gets on a 1080p screen. What the window
 *  keeps from the box's height, at the default root font size, mirrors NowPlaying.svelte's two
 *  layouts. Original: `176` is `11rem`, the chrome above and below the box (the `--vid` calc).
 *  New layout: `368` is the titlebar and the player bar (~110), the view's top row and padding
 *  (80), and the lyric line and title block under the picture (11rem, `VIDEO_SIDE`). If any of
 *  those changes height, this does. */
export function wantedVideoHeight() {
	const px = appearance.classicPlayer
		? (window.innerHeight - 176) * 0.85
		: window.innerHeight - 368;
	return [360, 480, 720].find((h) => h >= px) ?? 720;
}

/** The loopback URL for a track's music video, resolving it at most once. */
export function videoUrlFor(videoId: string): Promise<string | null> {
	let p = videoUrls.get(videoId);
	if (!p) {
		// Silent on failure: a null answer is the ordinary case (the track has no video stream),
		// and the artwork staying put is already the right thing to show.
		p = api.videoStream(videoId, wantedVideoHeight()).catch(() => null);
		if (videoUrls.size >= 8) videoUrls.delete(videoUrls.keys().next().value!);
		videoUrls.set(videoId, p);
	}
	return p;
}

/** Forget a URL the element could not load, here and in Rust, so the next open resolves a fresh
 *  one instead of failing the same way. */
export function forgetVideoUrl(videoId: string) {
	videoUrls.delete(videoId);
	api.forgetVideoStream(videoId).catch(() => {});
}

/** Forget every one of them: another quality was picked. */
export const forgetVideoUrls = () => videoUrls.clear();

/** When the user last started something that has not begun playing yet (`opensForVideo`). */
let pressedAt: number | null = null;

/** The user just started something: if it turns out to be a video, the player view opens on it. */
export const expectVideo = () => {
	pressedAt = Date.now();
};

/** Playing something leaves the page as it is, unless a video starts or the user turned this on
 *  for everything (#64). Call it before the play itself: the track's start is what it waits for. */
export const openPlayer = () => {
	expectVideo();
	if (appearance.showPlayerOnPlay) np.open = true;
};

/** Play one track (a search row, a song card, a shelf). */
export function playSong(song: SongItem) {
	openPlayer();
	return api.play(song);
}

export const auth = $state({
	account: null as Account | null,
	/** Signed out by the user just now, for the sign-in screen to say so. */
	signedOut: false,
	// Bumped on every sign-in/out. The root layout keys the page on it, so the current route
	// remounts and refetches — home/browse data is per-account and otherwise stays stale until
	// the user navigates away and back.
	epoch: 0
});

// The signed-in user's library (playlists + liked), shared by the sidebar list and the Library page
// so a create reflects in both instantly (context/11 UI contract, optimistic updates).
export const library = $state({
	items: [] as BrowseItem[],
	loaded: false,
	loading: false,
	error: null as string | null,
	// Saved albums and artists. Only the Library page renders them, but they live here rather than in
	// that page's local state so leaving and coming back paints the cached grid instead of a skeleton
	// while the requests go out again.
	albums: [] as BrowseItem[],
	artists: [] as BrowseItem[],
	// Artists ▸ Subscriptions. `artists` is the artists behind your songs, which is a different list.
	subscriptions: [] as BrowseItem[],
	extrasLoaded: false,
	extrasLoading: false,
	extrasError: null as string | null
});

// Account switches can happen while a library request is still in flight. A generation lets the
// old response finish harmlessly instead of overwriting the newly selected channel's data.
let libraryGeneration = 0;

function resetLibraryForAccount() {
	libraryGeneration++;
	library.items = [];
	savedIn.map = {};
	savedIn.readOnly = [];
	library.loaded = false;
	library.loading = false;
	library.error = null;
	library.albums = [];
	library.artists = [];
	library.subscriptions = [];
	library.extrasLoaded = false;
	library.extrasLoading = false;
	library.extrasError = null;
}

/** Fetch the library once (or force a refresh). No-op while a load is in flight. */
export async function loadLibrary(force = false) {
	if (library.loading || (library.loaded && !force)) return;
	const generation = libraryGeneration;
	library.loading = true;
	library.error = null;
	try {
		const items = await api.getLibrary();
		if (generation !== libraryGeneration) return;
		library.items = items;
		library.loaded = true;
	} catch (e) {
		if (generation === libraryGeneration) library.error = String(e);
		// Run at startup, often before the network is up: without this the sidebar keeps only the
		// local playlists until something else asks again (#483).
		if (isUnreachable(String(e)))
			whenBackOnline(() => generation === libraryGeneration && loadLibrary());
		// The account's half failed (offline, most likely), and the playlists on this machine need
		// no network: show them anyway rather than an empty sidebar.
		refreshLocalPlaylists();
	} finally {
		if (generation === libraryGeneration) library.loading = false;
	}
}

/** Saved albums, artists and subscriptions, same caching rules as `loadLibrary`. */
export async function loadLibraryExtras(force = false) {
	if (library.extrasLoading || (library.extrasLoaded && !force)) return;
	const generation = libraryGeneration;
	library.extrasLoading = true;
	library.extrasError = null;
	try {
		const [albums, artists, subscriptions] = await Promise.all([
			api.getLibraryAlbums(),
			api.getLibraryArtists(),
			api.getLibrarySubscriptions()
		]);
		if (generation !== libraryGeneration) return;
		library.albums = albums;
		library.artists = artists;
		library.subscriptions = subscriptions;
		library.extrasLoaded = true;
	} catch (e) {
		if (generation === libraryGeneration) library.extrasError = String(e);
		if (isUnreachable(String(e)))
			whenBackOnline(() => generation === libraryGeneration && loadLibraryExtras());
	} finally {
		if (generation === libraryGeneration) library.extrasLoading = false;
	}
}

/**
 * Create a playlist and put it in the library straight away, so every view has it. `local` keeps
 * it on this machine (#251), which is the only kind there is while signed out. Answers the new
 * library row, for a caller that goes on to add songs to it.
 */
export async function createLibraryPlaylist(title: string, local: boolean): Promise<BrowseItem> {
	const id = await api.createPlaylist(title, local);
	if (local) {
		// SQLite already has it, so read the real row back rather than guessing at one.
		await refreshLocalPlaylists();
		return (
			library.items.find((i) => i.id === id) ?? {
				kind: 'playlist',
				id,
				title,
				subtitle: t('library.local_playlist_subtitle', { count: 0 })
			}
		);
	}
	// YouTube's library browse is eventually-consistent and won't include a brand-new playlist for a
	// few seconds, so surface it immediately instead of refetching.
	const browseId = id.startsWith('VL') ? id : `VL${id}`;
	// The owner line in YouTube's own format ("<owner> • N tracks"), because that is what
	// `ownedByUser` reads to know this one is yours before the library reloads and says so itself.
	const subtitle = auth.account?.name ? `${auth.account.name} \u2022 0 tracks` : undefined;
	const item: BrowseItem = { kind: 'playlist', id: browseId, title, subtitle };
	library.items = [item, ...library.items];
	return item;
}

/**
 * Re-read the playlists on this machine into the library list, after anything that changed one
 * (its count and its artwork follow the tracks). One SQLite read, so this is cheaper and more
 * honest than patching a subtitle. They sit right after On Repeat, where `get_library` puts them.
 */
export async function refreshLocalPlaylists(): Promise<void> {
	let local: BrowseItem[];
	try {
		local = await api.getLocalPlaylists();
	} catch {
		return;
	}
	const rest = library.items.filter((i) => !api.isLocalPlaylist(i.id));
	const at = rest[0]?.id === api.ON_REPEAT_ID ? 1 : 0;
	library.items = [...rest.slice(0, at), ...local, ...rest.slice(at)];
}

/** Optimistically apply an edit to a library playlist's row (sidebar + Library grid), so a rename
 *  or a new cover shows up everywhere without a refetch. */
export function patchLibraryPlaylist(playlistId: string, patch: Partial<BrowseItem>) {
	library.items = library.items.map((it) => (it.id === playlistId ? { ...it, ...patch } : it));
}

/**
 * A playlist was deleted: out of the library, the Shortcuts grid, the pins and the recents, and out
 * of the saved-in index, so nothing is left pointing at a page that no longer opens.
 */
export function forgetPlaylist(playlistId: string) {
	library.items = library.items.filter((i) => i.id !== playlistId);
	for (const [videoId, ids] of Object.entries(savedIn.map)) {
		if (ids.includes(playlistId)) savedIn.map[videoId] = ids.filter((id) => id !== playlistId);
	}
	pl.forgetIds(personal, [playlistId]);
	savePersonal();
}

/** Optimistically bump the "N tracks" count in a library playlist's subtitle (sidebar + Library). */
export function bumpLibraryTrackCount(playlistId: string, delta: number) {
	// Ours to count exactly, in the UI's own words: re-read it rather than edit YouTube's text.
	if (api.isLocalPlaylist(playlistId)) {
		refreshLocalPlaylists();
		return;
	}
	library.items = library.items.map((it) => {
		if (it.id !== playlistId || !it.subtitle) return it;
		// YouTube writes the count in the UI's language ("6 tracks", "12 композицій", "트랙 6개"), so
		// bump the last number and leave the words alone. English is the one plural we can fix up.
		const subtitle = it.subtitle
			.replace(/\d(?:[\d,.\s]*\d)?(?=\D*$)/, (m) =>
				Math.max(0, parseInt(m.replace(/\D/g, ''), 10) + delta).toLocaleString()
			)
			.replace(/\b([\d,]+) tracks?$/, (_, n) => `${n} track${n === '1' ? '' : 's'}`);
		return { ...it, subtitle };
	});
}

// --- Saved-in-playlists index (Rust commands::playlist_index) ---------------------------------

/**
 * videoId → the ids of your own playlists holding it, mirrored from SQLite. Track rows read it to
 * draw the "saved" checkmark, so every add and remove patches it in place: waiting for the next
 * crawl would leave the row lying about a playlist the user just put it in.
 */
export const savedIn = $state({
	map: {} as Record<string, string[]>,
	/** Library playlists the crawl found you can't edit, which the add-to-playlist picker hides. */
	readOnly: [] as string[]
});

/**
 * The playlists holding `videoId`, in library order. Resolved against `library.items` rather than
 * carrying titles of its own, so a playlist deleted or unsaved anywhere stops being named here the
 * moment the library list drops it.
 */
export function savedPlaylists(videoId: string): BrowseItem[] {
	const ids = savedIn.map[videoId];
	if (!ids?.length) return [];
	// Liked Music is indexed (it is what fills the heart on a search row) but never named here:
	// the thumbs-up next to the chip already says it.
	const holding = new Set(ids.filter((id) => id !== api.LIKED_MUSIC_ID));
	return library.items.filter((it) => holding.has(it.id));
}

// Module-level, so the whole list shares one answer: a per-row `Object.keys` over a five-figure
// map would be paid a thousand times a paint.
const indexHasAnything = $derived(Object.keys(savedIn.map).length > 0);

/** Whether anything is indexed at all, which is what decides if a row reserves the mark's slot. */
export const anySaved = () => indexHasAnything;

/**
 * Load the index: the stored one first so rows mark up immediately, then whatever a refresh crawl
 * turns up. Generation-guarded like the library itself, so an account switch mid-flight can't
 * paint the previous channel's playlists.
 */
export async function loadSavedIndex() {
	const generation = libraryGeneration;
	const apply = (map: Record<string, string[]>) => {
		if (generation === libraryGeneration) savedIn.map = map;
	};
	// Before the crawl as well as after: a stale index can take a while to re-walk, and the stored
	// list is right for every playlist that hasn't changed hands since.
	const applyReadOnly = () =>
		api
			.readonlyPlaylists()
			.then((ids) => {
				if (generation === libraryGeneration) savedIn.readOnly = ids;
			})
			.catch(() => {});
	await applyReadOnly();
	await api
		.playlistIndex()
		.then(apply)
		.catch(() => {});
	await api
		.syncPlaylistIndex()
		.then(apply)
		.catch(() => {});
	await applyReadOnly();
}

/** Every one of `videoIds` is now in `playlistId`, refused duplicates included: YouTube saying the
 *  playlist already holds a track is the same fact the mark shows. */
export function noteSavedIn(playlistId: string, videoIds: string[]) {
	for (const videoId of videoIds) {
		const ids = savedIn.map[videoId] ?? [];
		if (!ids.includes(playlistId)) savedIn.map[videoId] = [...ids, playlistId];
	}
}

export function noteUnsavedFrom(playlistId: string, videoId: string) {
	const ids = savedIn.map[videoId];
	if (ids?.includes(playlistId)) savedIn.map[videoId] = ids.filter((id) => id !== playlistId);
}

// --- The user's own music (Rust local.rs) ------------------------------------------------------

/**
 * Music that is no longer on disk, from a scan or from a play attempt that found nothing there. The
 * Shortcuts grid, sidebar pins and recents drop those ids in the same tick; nothing is left to fail
 * later. The Local and cloud lists hear of it on their own (`own.svelte.ts`).
 */
export function forgetLocal(removed: string[]) {
	if (!removed.length) return;
	const dropped = pl.forgetIds(personal, removed);
	savePersonal();
	if (dropped)
		toast(
			dropped === 1
				? t('toasts.shortcuts_dropped_one')
				: t('toasts.shortcuts_dropped', { count: dropped })
		);
}

/** After the folders are read: of what is pinned or recent, forget what is gone. */
async function forgetMissing() {
	const kept = [...personal.picks.map((p) => p.id), ...personal.pins, ...Object.keys(personal.recent)];
	const own = kept.filter((id) =>
		[api.LOCAL_SONG_PREFIX, api.LOCAL_ALBUM_PREFIX, api.LOCAL_ARTIST_PREFIX].some((p) =>
			id.startsWith(p)
		)
	);
	if (own.length) forgetLocal(await api.ownMissing([...new Set(own)]).catch(() => []));
}

// --- Personalization: the Shortcuts grid, sidebar pins, play recency (see personal.ts) ----------
// The Shortcuts grid holds what the user puts in it, plus the one tile the app suggests (On
// Repeat, via `seedOnRepeatPick`). See `personal.ts`.
// localStorage rather than SQLite: only the webview ever reads this, so a table + commands + a
// `UI_SETTINGS` allowlist entry would buy nothing. Loaded at module scope (guarded like the layout's
// `initTheme`) so the sidebar and home grid render sorted on the very first paint.
// ponytail: move to db.rs if it ever needs to be account-scoped or readable outside the webview.
const PERSONAL_KEY = 'aura:personal';

export const personal = $state<Personal>(pl.empty());

if (browser) {
	try {
		Object.assign(personal, pl.hydrate(JSON.parse(localStorage.getItem(PERSONAL_KEY) ?? 'null')));
	} catch {
		// Unreadable blob — start clean rather than break startup.
	}
}

function savePersonal() {
	if (!browser) return;
	try {
		setWebPref(PERSONAL_KEY, JSON.stringify(personal));
	} catch {
		// Quota or a locked store: personalization is best-effort, never fatal.
	}
}

/** Add to Shortcuts (evicting the tile gone longest unplayed when the grid is full). */
export function addPick(item: BrowseItem) {
	const added = pl.addPick(personal, item);
	savePersonal();
	toast.success(t(added ? 'toasts.added_to_shortcuts' : 'toasts.already_in_shortcuts'));
}

/** Drop landed: move (or add) a tile so it sits before `beforeId` — null appends. No toast: the
 *  grid rearranging under the cursor is its own feedback. */
export function placePick(item: BrowseItem, beforeId: string | null) {
	pl.placePick(personal, item, beforeId);
	savePersonal();
}

export function removePick(id: string) {
	pl.removePick(personal, id);
	savePersonal();
}

/** How many songs On Repeat needs before it's worth a tile on the grid. */
const ON_REPEAT_SEED_MIN = 5;

/**
 * Put On Repeat on the Shortcuts grid once it has enough songs to be useful: the one tile the app
 * adds by itself. Called on every home visit; `seedPick` owns the "should this go on" decision, so
 * removing the tile is permanent no matter how many times this runs. Cheap to repeat: On Repeat is
 * built from local SQLite, so the fetch never touches the network.
 */
export async function seedOnRepeatPick() {
	try {
		const onRepeat = await api.getPlaylist(api.ON_REPEAT_ID);
		if (onRepeat.items.length < ON_REPEAT_SEED_MIN) return;
		const added = pl.seedPick(personal, {
			kind: 'playlist',
			id: api.ON_REPEAT_ID,
			title: onRepeat.title ?? 'On Repeat',
			// Not a track count: the tile is stored as-is, so a number here would go stale the next
			// time the playlist re-ranks itself.
			subtitle: 'Your most played'
		});
		if (added) savePersonal();
	} catch {
		// No tile this time; the next home visit tries again.
	}
}

/**
 * Edit home writes through this as you go: the page behind the panel is the preview. `order` is
 * every section key the panel listed, in display order, hidden ones included, so a hidden section
 * that keeps its slot comes back where it was.
 */
export function saveHome(patch: Partial<pl.HomeLayout>) {
	personal.home = { ...personal.home, ...patch };
	savePersonal();
}

export function resetHome() {
	pl.resetHome(personal);
	savePersonal();
}

/** Carry a pre-#476 arrangement over from shelf titles to kinds. See `pl.adoptKinds`. */
export function adoptHomeKinds(sections: { title: string; kind?: string }[]) {
	if (pl.adoptKinds(personal, sections)) savePersonal();
}

/** Called from every card click app-wide, so only persist when the id was actually on the grid. */
export function touchPick(id: string) {
	if (pl.touchPick(personal, id)) savePersonal();
}

/** The search page's history: a query it ran, one the user took out, or all of them. */
export function noteSearch(query: string) {
	if (prefs.searchPaused || !pl.noteSearch(personal, query)) return;
	savePersonal();
	api.searchMade(query).catch(() => {});
}
export function forgetSearch(query: string) {
	pl.forgetSearch(personal, query);
	savePersonal();
	api.searchForgotten(query).catch(() => {});
}
/** The list alone, as on Android: what the search learnt has a button of its own in Settings. */
export function clearSearches() {
	pl.clearSearches(personal);
	savePersonal();
}

/**
 * Save a playlist/album/artist to the library from this machine, or take it back out. Returns the
 * new state. Not account-scoped and never cleared on sign-in: what a signed-out user saved is still
 * theirs afterwards, sitting next to whatever YouTube says their library holds.
 */
export function toggleSaved(item: BrowseItem): boolean {
	const saved = pl.toggleSaved(personal, item);
	savePersonal();
	return saved;
}

export const isSaved = (id: string): boolean => pl.isSaved(personal, id);

/** Saved here and pushed to the account: while signed in, unsaving it belongs on the item's page,
 *  where the button knows which write to send. Signed out, this row is the only library there is. */
export const isSynced = (id: string): boolean => pl.isSynced(personal, id);

/**
 * Put one saved card on the account. `known` is the library's playlist grid when the caller already
 * has it. Answers what happened: 'saved', 'already' when YouTube's own copy made it a no-op, or
 * 'unsupported' for a kind YouTube has nothing to save (a song, which lives in Liked Music).
 */
async function pushSaved(
	item: BrowseItem,
	known?: Set<string>
): Promise<'saved' | 'already' | 'unsupported'> {
	if (item.kind === 'album') {
		// YouTube's own answer, so it can't be liked twice. The album's audio playlist is the like
		// target and only its page carries it, which is what this fetch is for.
		const album = await api.getAlbum(item.id);
		if (album.inLibrary) return 'already';
		if (!album.playlistId) throw new Error('no album playlist');
		await api.setAlbumSaved(album.playlistId, true, item.id, album);
	} else if (item.kind === 'artist') {
		// The subscribe button's channel is often not the browseId (#193), and only the artist page
		// carries it. The page also answers "already subscribed", which the library's artist grid
		// can't: it is built from the songs in your library, not from subscriptions.
		const artist = await api.getArtist(item.id);
		if (artist.subscribed) return 'already';
		await api.subscribe(artist.channelId, true, item.title, artist.avatar ?? artist.thumbnail);
	} else if (item.kind === 'playlist') {
		// A playlist is liked by its browseId (Rust strips the `VL`), and it lands in the same grid
		// `known` was built from, so a hit there means it is already saved.
		if (known?.has(item.id)) return 'already';
		await api.setAlbumSaved(item.id, true);
	} else {
		return 'unsupported';
	}
	return 'saved';
}

/**
 * Is this card in the library, wherever the library happens to live: saved on this machine, or on
 * the signed-in account. Albums and artists only answer once `loadLibraryExtras` has run, which is
 * why it runs with the library at startup and on sign-in, and again from a menu if that failed.
 *
 * Songs are not here: their library is Liked Music (Library ▸ Songs browses `FEmusic_liked_videos`),
 * so `isLiked` is the answer and TrackMenu uses it.
 */
export function inLibrary(item: BrowseItem): boolean {
	if (pl.isSaved(personal, item.id)) return true;
	if (!auth.account?.signedIn) return false;
	const has = (list: BrowseItem[]) => list.some((i) => i.id === item.id);
	if (item.kind === 'artist') return has(library.artists) || has(library.subscriptions);
	return has(item.kind === 'album' ? library.albums : library.items);
}

/**
 * The menu's "Save to library": the local row always (it is the whole library signed out, and it is
 * what makes the indicator flip everywhere at once), plus the matching write on the account when
 * signed in, flagged `synced` so the Library's sync button has nothing left to push for it.
 */
export async function addToLibrary(item: BrowseItem): Promise<'saved' | 'already'> {
	// Whatever the menu was showing, say so instead of writing again: the card can have landed in
	// the account library from another device since this view was fetched.
	if (inLibrary(item)) return 'already';
	const known = item.kind === 'playlist' ? new Set(library.items.map((i) => i.id)) : undefined;
	pl.toggleSaved(personal, item);
	savePersonal(); // before the write: a rejected push must not lose the local row too
	if (!auth.account?.signedIn) return 'saved';
	const result = await pushSaved(item, known);
	if (result !== 'unsupported') {
		pl.markSynced(personal, [item.id]);
		savePersonal();
	}
	return result === 'already' ? 'already' : 'saved';
}

/**
 * Yours by definition, so there is no "remove from library" to offer: a playlist you made (YTM's
 * library subtitle is "<owner> • N tracks", and on your own it names you), your uploads, Liked
 * Music and the locally-built On Repeat. Everything else in the library got there by being saved,
 * and can be unsaved.
 *
 * ponytail: the owner name, because the grid browse carries no ownership flag (only a playlist's
 * own page does, via `musicEditablePlaylistDetailHeaderRenderer`). If this ever reads wrong, the
 * removal it wrongly offers is a no-op and `loadLibrary(true)` puts the row straight back.
 */
export function ownedByUser(item: BrowseItem): boolean {
	if (item.id === api.LIKED_MUSIC_ID || item.id === api.ON_REPEAT_ID || api.isLocalId(item.id))
		return true;
	if (item.isUpload) return true;
	// Library ▸ Artists is built from your songs, so an artist there has no write that takes it out.
	// A subscription can be undone, and so can a save from here (a menu's save, the page's Subscribe).
	if (item.kind === 'artist')
		return !pl.isSaved(personal, item.id) && !library.subscriptions.some((i) => i.id === item.id);
	if (item.kind !== 'playlist') return false;
	const me = auth.account?.name?.trim();
	if (!me) return false;
	// The library's own row wins: a card from a home shelf carries a different subtitle.
	const row = library.items.find((i) => i.id === item.id) ?? item;
	return (row.subtitle ?? '').split('\u2022')[0].trim() === me;
}

/**
 * Take a card back out of the library: the local row, and the account's own copy when signed in
 * (an album's like, an artist's subscription, a saved playlist's like). Optimistic, like every
 * other library write here, and reverted if YouTube says no. Not for the kinds `ownedByUser`
 * covers, which have nothing to undo.
 */
export async function removeFromLibrary(item: BrowseItem): Promise<void> {
	const wasSaved = pl.isSaved(personal, item.id);
	if (wasSaved) {
		pl.toggleSaved(personal, item);
		savePersonal();
	}
	if (!auth.account?.signedIn) return;
	// Not `library.artists`: an unsubscribe doesn't take an artist's songs out of the library.
	const { items, albums, subscriptions } = library;
	library.items = items.filter((i) => i.id !== item.id);
	library.albums = albums.filter((i) => i.id !== item.id);
	library.subscriptions = subscriptions.filter((i) => i.id !== item.id);
	try {
		if (item.kind === 'album') {
			// The like sits on the album's audio playlist, which only its page carries.
			const album = await api.getAlbum(item.id);
			if (album.inLibrary && album.playlistId)
				await api.setAlbumSaved(album.playlistId, false, item.id, album);
		} else if (item.kind === 'artist') {
			// Same channel lookup as `pushSaved`. Unsubscribing the browseId was a 400 for every
			// artist, and an artist the account never subscribed to has nothing to undo.
			const artist = await api.getArtist(item.id);
			if (artist.subscribed) await api.subscribe(artist.channelId, false);
		} else if (item.kind === 'playlist') {
			await api.setAlbumSaved(item.id, false);
		}
	} catch (e) {
		library.items = items;
		library.albums = albums;
		library.subscriptions = subscriptions;
		if (wasSaved) {
			pl.toggleSaved(personal, item);
			savePersonal();
		}
		throw e;
	}
}

/**
 * Mirror an account-side save into the local library row: the artist page's Subscribe, the album
 * page's Save. Without it a card's ⋯ menu would keep offering "Save to library" for something the
 * account already holds, since the library's artist grid is built from songs, not subscriptions.
 * Flagged `synced`, so the Library's sync button doesn't count it and no menu offers a local-only
 * removal of a row YouTube owns.
 */
export function noteLibrary(item: BrowseItem, saved: boolean) {
	if (saved !== pl.isSaved(personal, item.id)) pl.toggleSaved(personal, item);
	if (saved) pl.markSynced(personal, [item.id]);
	savePersonal();
}

/**
 * Push everything saved on this machine into the signed-in account. The local rows stay put and are
 * only flagged `synced`: they are the whole library again the moment the user signs out, and
 * `mergeSaved` dedupes the two copies into one card while signed in. Sequential, like every other
 * bulk write here (a library is a handful of requests, don't hammer). Anything that fails keeps its
 * flag off, so pressing the button again retries exactly what's left.
 */
export async function syncSavedToYouTube(): Promise<{ synced: number; failed: number }> {
	// Fresh: "is this already in the account" is the whole duplicate check.
	await loadLibrary(true);
	const known = new Set(library.items.map((i) => i.id));
	const done: string[] = [];
	let failed = 0;
	for (const item of pl.unsynced(personal)) {
		try {
			if ((await pushSaved(item, known)) === 'unsupported') continue;
			done.push(item.id);
		} catch {
			failed++;
		}
	}
	if (done.length) {
		pl.markSynced(personal, done);
		savePersonal();
		// No refetch: YouTube's library browse is eventually consistent and won't list a just-liked
		// album for a few seconds (same reason `createLibraryPlaylist` prepends). The local rows are
		// still on screen through `mergeSaved`, so there is nothing to bridge.
	}
	return { synced: done.length, failed };
}

export function togglePin(id: string) {
	const result = pl.togglePin(personal, id);
	if (result === 'full') toast.error(t('toasts.pins_full', { max: pl.MAX_PINS }));
	else savePersonal();
	return result;
}

// Rating state that outlives one row. A song's `rating` is a snapshot from whenever its page was
// fetched, and the same song shows up in several places at once (a list row, its ⋯ menu, the player
// bar). One override map keyed by videoId keeps them all telling the same story; the current track
// stays owned by `playback.rating`, which the Rust side reseeds on every track change.
const ratings = $state<Record<string, Rating>>({});

/** Overrides only: a dropped entry falls back to whatever the row was fetched with, which is right.
 *  So a hard clear on overflow is enough (the shape `artcolor.ts` uses) and there is no need for
 *  real LRU book-keeping: past MAX_OVERRIDES entries the whole map goes. */
const MAX_OVERRIDES = 500;
function capOverrides(map: Record<string, unknown>): void {
	if (Object.keys(map).length > MAX_OVERRIDES) for (const k in map) delete map[k];
}

export function ratingOf(song: SongItem): Rating {
	if (playback.now?.videoId === song.video_id) return playback.rating;
	// The saved-in index is the fallback, not an override: a `search` response carries no
	// `likeStatus` on any row (live-checked 2026-08-28), so without it every search result drew
	// itself unrated. A row that does state its rating still wins, since it is fresher than a
	// crawl up to six hours old.
	return (
		ratings[song.video_id] ??
		(isHidden('song', song.video_id) ? 'dislike' : undefined) ??
		song.rating ??
		(savedIn.map[song.video_id]?.includes(api.LIKED_MUSIC_ID) ? 'like' : 'indifferent')
	);
}

export const isLiked = (song: SongItem): boolean => ratingOf(song) === 'like';

/** Rate whatever is playing. Thin wrapper so the player bar and the mini player share one
 *  implementation (and one optimistic path) with every list row. */
export function toggleNowPlayingRating(want: 'like' | 'dislike' = 'like'): Promise<void> {
	const n = playback.now;
	if (!n) return Promise.resolve();
	return toggleRating(
		{
			video_id: n.videoId,
			title: n.title,
			artists: n.artists,
			artist_id: n.artistId,
			artist_runs: n.artistRuns
		},
		want
	);
}

// --- Volume ------------------------------------------------------------------------------------
// Shared by the player bar and the mini player, which means there is one behaviour to get right
// instead of two to keep in step.

// Live while dragging (the user hears it), coalesced to one update per frame so a drag doesn't
// flood IPC. One *frame*, not a 100ms throttle, because mpv has no volume ramp: `ao_apply_gain`
// (audio/out/ao.c) multiplies the next output buffer by the new gain and that's it, so every
// update is a step discontinuity in the waveform and the bigger the step the louder the click.
// At 100ms a drag landed as a handful of ~12dB jumps, which popped audibly; a frame keeps each
// step small enough to be masked by the music.
// ponytail: smaller steps, not a real ramp. If a fast drag still pops, slew toward the target in
// Rust (~30ms of small steps, cancelled by the next set_volume) rather than shrinking this again.
let volFrame: number | null = null;

export function dragVolume(v: number) {
	playback.volume = v;
	if (volFrame !== null) return;
	volFrame = requestAnimationFrame(() => {
		volFrame = null;
		api.setVolume(playback.volume);
	});
}

/** Pointer released: always send the final value, pending frame or not. */
export function commitVolume(v: number) {
	if (volFrame !== null) {
		cancelAnimationFrame(volFrame);
		volFrame = null;
	}
	playback.volume = v;
	api.setVolume(v);
	// Persisted here rather than in Rust's `set_volume`: a drag calls that once per frame and every
	// settings write is an fsync. A commit is one per gesture, and it's the level to reopen at.
	api.setSetting('volume', String(v)).catch(() => {});
}

/**
 * One keyboard step of volume (Ctrl+> / Ctrl+<). Live like a drag, so a held key gets one IPC per
 * frame instead of one per repeat, and persisted only once the presses stop: a settings write is an
 * fsync, and a run of taps is one gesture the same way a drag is.
 */
let volSettle: ReturnType<typeof setTimeout> | undefined;

export function nudgeVolume(delta: number) {
	dragVolume(Math.min(100, Math.max(0, playback.volume + delta)));
	clearTimeout(volSettle);
	volSettle = setTimeout(() => commitVolume(playback.volume), 400);
}

/**
 * Mouse wheel over the volume slider. Same gesture as a run of key presses, so it reuses the nudge
 * path (live per frame, persisted once the scrolling stops). preventDefault keeps the page from
 * scrolling underneath: Svelte only forces passive listeners on touch events, not wheel.
 */
export function wheelVolume(e: WheelEvent) {
	e.preventDefault();
	nudgeVolume(e.deltaY < 0 ? 5 : -5);
}

/**
 * Session effects (the "Advanced" dialog). Show confirmed values while Rust applies an atomic
 * update; a missing pitch/reverb filter leaves the previous settings intact.
 */
export function setTempoPitch(speed: number, semitones: number, reverb = playback.reverb) {
	return api.setPlaybackParams(speed, semitones, reverb).catch((e) => {
		toast.error(String(e));
		playback.reverb = { ...playback.reverb }; // Discard a slider draft if Rust refused it.
	});
}
// playback-effects-check:end

/** The podcast skip (#500), in the episode's own seconds whatever the tempo. Past the end is the
 *  end, which advances the queue the way finishing the episode would. */
export const SKIP_SECS = 15;
export function skipBy(secs: number) {
	seekTo(playback.position + secs);
}

/** Seek the playing track to `secs`, clamped to its length. The bar moves at once instead of
 *  waiting for the next position tick. */
export function seekTo(secs: number) {
	const to = Math.max(0, Math.min(secs, playback.duration || Infinity));
	playback.position = to;
	playback.positionAt = performance.now();
	api.seek(to);
}

function isUnavailableReason(k: string): k is api.KaraokeUnavailableReason {
	return ['not_installed', 'corrupt', 'vc_runtime', 'load_failed', 'proxy', 'stopped'].includes(k);
}

export function toggleKaraoke() {
	const previous = playback.karaoke;
	const next = !previous;
	if (next && !karaokeModels[karaokeSelection.model]?.installed) {
		karaokeConsent.model = karaokeSelection.model;
		karaokeConsent.enableAfter = true;
		karaokeConsent.open = true;
		return;
	}
	playback.karaoke = next;
	if (!next) {
		for (const k in karaokeByTrack) delete karaokeByTrack[k];
		for (const k in karaokeStreaming) delete karaokeStreaming[k];
		karaokeQueue.slots = [];
		syncKaraokeStatus();
	}
	api.setKaraoke(next)
		.then(() => {
			if (next) karaokeAvailability.reason = undefined;
		})
		.catch((e) => {
			playback.karaoke = previous;
			const key = String(e);
			if (isUnavailableReason(key)) {
				toast.error(t(`karaoke.unavailable.${key}`));
			} else {
				toast.error(t('karaoke.error.failed'));
			}
			// Picks up the reason, so the button can show it instead of just failing again.
			void refreshKaraokeAvailability();
		});
}

export async function retryKaraoke(_manual = true): Promise<void> {
	try {
		await api.karaokeRetryFailed();
	} catch {
		// Never throws
	}
}

// Mute *is* volume 0 — no separate flag, so dragging the slider off zero un-mutes for free and the
// icon can't disagree with what you hear. Remembers the level to come back to; falls back to 100
// when the user dragged to zero themselves (nothing was remembered).
let preMute = 100;

export function toggleMute() {
	const muted = playback.volume === 0;
	if (!muted) preMute = playback.volume;
	commitVolume(muted ? preMute || 100 : 0);
}

/** Hand over to the floating widget (Rust `mini.rs`); the app hides to the tray behind it. */
export function openMiniPlayer() {
	api.openMini().catch((e) => toast.error(String(e)));
}

/** Advance the repeat mode: off → all → one → off. */
export function cycleRepeat(): Promise<void> {
	const r = playback.queue.repeat ?? 'off';
	return api.setRepeat(r === 'off' ? 'all' : r === 'all' ? 'one' : 'off');
}

// A function, not a const map: a map built at module load freezes whatever language was active
// then, and the language can be changed without a reload.
const rated = (r: Rating) =>
	t(r === 'like' ? 'toasts.liked' : r === 'dislike' ? 'toasts.disliked' : 'toasts.rating_removed');

/** Optimistic rating change, reverted if YouTube rejects it. `msg` overrides the toast, for the
 *  callers that clear a like by another name (out of Library ▸ Songs, which is that same list). */
async function rate(song: SongItem, next: Rating, msg?: string) {
	if (ratingOf(song) === next) return;
	try {
		await setRating(song, next);
		toast.success(msg ?? rated(next));
	} catch (e) {
		toast.error(String(e));
	}
}

/**
 * The rating write and everything that has to move with it: the override every list and ⋯ menu
 * reads, the player bar's own rating, the saved-in index and the Library ▸ Songs cache. A caller
 * that skips this (the playlist page's unlike, which is a removal to the user) leaves the rest of
 * the UI showing the old answer until a reload.
 *
 * Throws whatever the write threw, with the override already put back, so a caller removing
 * several rows can tell which ones survived. It toasts nothing: that is the caller's, because one
 * toast per row is not a bulk removal.
 */
export async function setRating(song: SongItem, next: Rating): Promise<void> {
	const prev = ratingOf(song);
	const isNow = playback.now?.videoId === song.video_id;
	ratings[song.video_id] = next;
	capOverrides(ratings);
	if (isNow) playback.rating = next;
	try {
		await api.rate(song, next);
	} catch (e) {
		ratings[song.video_id] = prev;
		if (isNow) playback.rating = prev;
		throw e;
	}
	// The queue's copy when it has one: the player bar rates with a title and nothing else.
	const full = playback.queue.items.find((i) => i.video_id === song.video_id) ?? song;
	if (api.isLocalId(song.video_id)) return; // the rest is of the account, which knows no files
	api.downloadLiked(full, next === 'like').catch(() => {});
	// Keep the index in step: it outlives this override on a reload, and the crawl that would
	// otherwise correct it runs at most every six hours.
	if (next === 'like') noteSavedIn(api.LIKED_MUSIC_ID, [song.video_id]);
	else noteUnsavedFrom(api.LIKED_MUSIC_ID, song.video_id);
	// Library ▸ Songs *is* the liked-videos browse, and its tab paints from the cache without
	// revalidating, so a like from anywhere else has to drop it or the row is missing for 5 min.
	invalidateCached(LIBRARY_SONGS_KEY);
}

// Library membership for songs, overriding what the row was fetched with — the same trick as
// `ratings` above and for the same reason: one song shows up in a list, its ⋯ menu and the queue at
// once, and all three have to agree the moment one of them writes.
const songLibrary = $state<Record<string, boolean>>({});

type LibraryToggle = NonNullable<SongItem['library']>;

// The toggle for songs whose row came without one, fetched when their menu opens (#680): a search
// row comes from an anonymous request and has no account to carry one for, and neither do home
// and artist cards. `null` once YouTube answered without one. Keyed by account as well, since the
// tokens are the account's.
const lookedUp = $state<Record<string, LibraryToggle | null>>({});
const lookingUp = $state<Record<string, true>>({});
const lookupKey = (song: SongItem) => `${auth.epoch}:${song.video_id}`;

/** The row's own toggle, or one looked up for it. */
function libraryOf(song: SongItem): LibraryToggle | undefined {
	return song.library ?? lookedUp[lookupKey(song)] ?? undefined;
}

/**
 * Fetch the toggle for a song whose row had none: one signed-in `/next` for the song, whose row for
 * it carries the same menu as a playlist row. Videos are skipped, since YouTube gives no video one
 * (0 of 50 radio rows, live-checked 2026-11-16), and so is anything without an account to save to.
 * A failed lookup is not recorded, so the next open asks again.
 */
export async function lookUpSongLibrary(song: SongItem): Promise<void> {
	const k = lookupKey(song);
	if (song.library || song.is_video || song.is_upload || api.isLocalId(song.video_id)) return;
	if (!auth.account?.signedIn || k in lookedUp || lookingUp[k]) return;
	lookingUp[k] = true;
	try {
		lookedUp[k] = (await api.song(song.video_id)).library ?? null;
		capOverrides(lookedUp);
	} catch {
		// Unrecorded: see above.
	} finally {
		delete lookingUp[k];
	}
}

/** A lookup for this song is in flight: the menu holds the item's place meanwhile. */
export function songLibraryPending(song: SongItem): boolean {
	return !!lookingUp[lookupKey(song)];
}

/** The token for the direction this song can move in, if the row carried one. A menu that offered
 *  only one way (see `LibraryToggle`) runs out after that one write, and the row hides the action
 *  until the list is fetched again — better than a button that answers "token expired". */
export function songLibraryToken(song: SongItem): string | undefined {
	const library = libraryOf(song);
	return inSongLibrary(song) ? library?.remove_token : library?.add_token;
}

/**
 * How a row in Library ▸ Songs can be taken back out, if it can at all.
 *
 * `token` when YouTube sent one with the row, which is the individually-saved case. Otherwise a
 * like is what put the song in that list (it browses `FEmusic_liked_videos`), so clearing the like
 * is the removal. A song that is only there because its album is saved has neither, and gets no
 * option: YouTube sends those rows without a menu, which is its own way of saying the album is
 * what holds them.
 */
export function songLibraryRemoval(song: SongItem): 'token' | 'like' | undefined {
	if (song.library?.remove_token) return 'token';
	return isLiked(song) ? 'like' : undefined;
}

/** Take a song out of Library ▸ Songs by whichever route it has. Answers whether it worked, so the
 *  list only drops the row on success. Toasts either way. */
export async function removeSongFromLibrary(song: SongItem): Promise<boolean> {
	const how = songLibraryRemoval(song);
	if (!how) return false;
	if (how === 'like') {
		await rate(song, 'indifferent', t('toasts.removed_from_library'));
		return ratingOf(song) !== 'like';
	}
	try {
		await api.setSongSaved(song.library!.remove_token!);
		songLibrary[song.video_id] = false;
		capOverrides(songLibrary);
		toast.success(t('toasts.removed_from_library'));
		return true;
	} catch (e) {
		toast.error(String(e));
		return false;
	}
}

/** In Library ▸ Songs? The row's own menu is the fallback; a write in this session wins. */
export function inSongLibrary(song: SongItem): boolean {
	return songLibrary[song.video_id] ?? libraryOf(song)?.in_library ?? false;
}

/**
 * Add a song to the library, or take it out. Nothing to do with the rating: Library ▸ Songs and
 * Liked Music are separate lists, and this write is a feedback token minted on the row itself, so
 * only songs YouTube sent a menu with can offer it (`song.library`).
 */
export async function toggleSongLibrary(song: SongItem): Promise<void> {
	const next = !inSongLibrary(song);
	const token = songLibraryToken(song);
	if (!token) return;
	songLibrary[song.video_id] = next; // optimistic
	capOverrides(songLibrary);
	try {
		await api.setSongSaved(token);
		invalidateCached(LIBRARY_SONGS_KEY); // the tab paints from cache; this changed what's in it
		toast.success(next ? t('library.saved_to_library') : t('toasts.removed_from_library'));
	} catch (e) {
		delete songLibrary[song.video_id];
		toast.error(String(e));
	}
}

/** Click the rating you already have to clear it, the way YouTube Music's own buttons work.
 *  One call either way: YouTube's states are exclusive, so a dislike un-likes on its own. A new
 *  dislike asks first whether it is the song or the artist, except in the mini player, which has
 *  no room for the question. */
export function toggleRating(song: SongItem, want: 'like' | 'dislike') {
	if (want === 'dislike' && !isMini) {
		askDislike(song);
		return Promise.resolve();
	}
	return rate(song, ratingOf(song) === want ? 'indifferent' : want);
}

/**
 * A play's source, until the queue it starts arrives. The sidebar sorts by last played and marks
 * the playing playlist off the queue (#646); recorded at the click, the row jumped to the top a
 * second or more before it turned the accent colour, since Rust sends the queue once the first
 * track has resolved. Recorded when that queue lands, both happen in the same update.
 */
let pendingRecent: { source: BrowseItem; sourceId: string } | null = null;

function landRecent(sourceId?: string | null) {
	if (!pendingRecent || sourceId !== pendingRecent.sourceId) return;
	pl.noteRecent(personal, pendingRecent.source);
	pendingRecent = null;
	savePersonal();
}

/**
 * Play a playlist/album/artist and record that it was played, which is what sorts the sidebar and
 * seeds Shortcuts. Every "play these tracks from somewhere" call site goes through this.
 * `sourceId` (playlist/album pages only) points autoplay at that context's radio.
 * `continuation` (the playlist page's next-page token) hands the rest of a long playlist to the
 * backend to walk in the background, so playback starts on the tracks already loaded.
 */
export async function playFrom(
	source: BrowseItem,
	items: SongItem[],
	start: number | null,
	sourceId?: string,
	shuffle?: boolean,
	continuation?: string
) {
	if (shuffle && sourceId && !(await askShuffleMemory(sourceId, items, !!continuation))) return;
	startFrom(source, sourceId);
	openPlayer();
	return api.playPlaylist(items, start, sourceId, source.title, shuffle, continuation);
}

/** What every play from a list does besides playing it. */
function startFrom(source: BrowseItem, sourceId?: string) {
	// No source id (On Repeat) or the queue already playing from it: no queue change to wait for.
	if (!sourceId || playback.queue.sourceId === sourceId) {
		pendingRecent = null;
		pl.noteRecent(personal, source);
	} else pendingRecent = { source, sourceId };
	pl.touchPick(personal, source.id);
	savePersonal();
}

/**
 * Shuffling a list that was left halfway: carry on without repeating what already played, or start
 * over? Answers false when the question is dismissed, and then nothing plays. `more`: the list has
 * pages that aren't loaded, so its length isn't known.
 */
async function askShuffleMemory(sourceId: string, items: SongItem[], more: boolean) {
	const lap = await api.shuffleHeard(sourceId, items).catch(() => []);
	const progress = shuffleProgress(lap, items, more);
	if (!progress.heard || progress.heard === progress.total) return true;
	const answer = await new Promise<ShuffleAnswer>((answer) => {
		ui.shuffleMemory?.answer(null);
		ui.shuffleMemory = { ...progress, answer };
	});
	if (answer === 'restart') await api.restartShuffle(sourceId, items).catch(() => {});
	return answer !== null;
}

/**
 * The smart mix of a list: shuffled, with new songs that fit it woven in and marked in the queue.
 * `items` is the whole list. With nothing to suggest the list plays shuffled, and says so.
 */
export async function playSmartMix(source: BrowseItem, items: SongItem[], sourceId: string) {
	if (!items.length) return;
	toast(t('discover.mix.making'));
	openPlayer();
	try {
		const mix = await api.playSmartMix(items, sourceId, source.title);
		startFrom(source, sourceId);
		if (!mix.suggestions) {
			toast(t('discover.mix.none'));
			await api.playPlaylist(items, null, sourceId, source.title, true);
		} else toast.success(mix.own ? t('discover.mix.started') : t('discover.mix.all_heard'));
	} catch (e) {
		toast.error(String(e));
	}
}

/** Tell the radar which artists are saved on this machine. The account's it reads by itself. */
export const followSavedArtists = () =>
	api.followInRadar(
		personal.saved.filter((s) => s.kind === 'artist').map((s) => ({ id: s.id, name: s.title }))
	);

/**
 * "Play next" / "Add to queue" from any surface (song menus, card menus, page headers). One
 * implementation so the wording is the same everywhere. Guests get their toast from the session
 * flow instead ("Added to the session queue."), so this one stays quiet for them.
 */
export async function enqueue(
	items: SongItem[],
	next: boolean,
	from?: string,
	continuation?: string
) {
	if (!items.length) return;
	try {
		// A "Play next" block is capped at the tracks the page has loaded: shoving 5000 in front of
		// what's playing isn't what anyone means by "next". "Add to queue" walks the rest.
		await (next ? api.playNext(items, from) : api.addToQueue(items, from, continuation));
	} catch (e) {
		toast.error(String(e));
		return;
	}
	const n = items.length;
	if (next)
		toast.success(n === 1 ? t('toasts.playing_next_one') : t('toasts.playing_next', { count: n }));
	else
		toast.success(
			n === 1 ? t('toasts.added_to_queue_one') : t('toasts.added_to_queue', { count: n })
		);
}

/**
 * Start a radio from any surface (song menus, card menus, page headers). One implementation so the
 * feedback is the same everywhere: radio is a network round trip before anything audibly happens,
 * so it says so up front rather than looking like the click was swallowed.
 */
export async function startRadio(
	kind: 'song' | 'artist' | 'album' | 'playlist',
	id: string,
	name?: string,
	start?: number
) {
	toast(t('toasts.starting_radio'));
	openPlayer();
	try {
		await api.startRadio(kind, id, name, start);
	} catch (e) {
		toast.error(String(e));
	}
}

/** `null`: dismissed. */
export type ShuffleAnswer = 'continue' | 'restart' | null;

// Transient UI state for write actions.
export const ui = $state({
	/** The "you've already heard part of this list" question. No `total`: the length isn't known. */
	shuffleMemory: null as {
		heard: number;
		total?: number;
		answer: (a: ShuffleAnswer) => void;
	} | null,
	addSongs: null as SongItem[] | null, // add-to-playlist picker target(s), full items for optimistic appends
	newPlaylist: null as { songs: SongItem[]; title?: string } | null, // the create-playlist dialog, what to add to it, a name to start from
	addPending: false, // one playlist batch at a time, even after the picker closes
	share: null as BrowseItem | null, // the share modal's target
	details: null as string | null, // the file whose details are being corrected
	shareAura: false, // the "Share Aura" screen: the app itself, not a song
	toast: null as Toast | null,
	settingsOpen: false, // the settings modal
	rescueOpen: false, // "Repair playback" (RescueDialog)
	tempoPitchOpen: false, // playback effects stay open when the current track menu is replaced
	settingsFocus: null as 'lyrics' | 'scrobbling' | 'karaoke' | null, // a section to open settings on, once
	scrobbleTrack: null as SongItem | null, // "Edit scrobble" from a track menu: the track to edit
	paletteOpen: false, // the Ctrl+K search palette
	/** The video is in its small window, and the size the app had before it. */
	float: null as { w: number; h: number } | null,
	theaterOpen: false, // fullscreen theater view (artwork + lyrics and/or queue)
	wrappedStory: null as Story | null, // the year (or month) told card by card over the app (WrappedStory.svelte)
	shortcutsOpen: false, // the Ctrl+H (⌘/ on macOS) keyboard-shortcuts list
	channelPickerOpen: false,
	channelPickerRequired: false, // true while a multi-channel login is not finalized yet
	channelIdentities: [] as AccountIdentity[],
	// A window's web process crashed or hung and the page was reloaded (#807): the main window's
	// notice, until the user closes it.
	webRecovery: null as WebRecovery | null,
	// Bumped by `refreshView`. The root layout keys the page on it alongside `auth.epoch`, so a
	// refresh remounts the current route the same way a sign-in does.
	epoch: 0,
	// Manual sidebar collapse, lg and up (below that the rail is already collapsed by the
	// breakpoint). Here rather than in Sidebar because the now-playing view and the fullscreen
	// lyrics panel are overlays that offset themselves by the sidebar's width.
	sidebarCollapsed: browser && localStorage.getItem('sidebar_collapsed') !== '0'
});

/**
 * Reload whatever page is on screen (the titlebar's refresh button, F5). Browse responses are
 * cached for five minutes, so dropping the cache is half of it and remounting the route is the
 * other half: every page fetches in `onMount`, so a remount is what re-runs the load.
 *
 * YouTube rotates the home feed per request (about a third of "Quick picks" comes back different),
 * which is what #177 was asking for; there is no per-shelf endpoint to refresh less than this.
 */
export function refreshView() {
	clearCached();
	forgetAhead();
	ui.epoch++;
}

/**
 * After a language change. The page remount alone leaves the sidebar and Library on YouTube's text
 * in the old language ("43 itens", "Playlist automática"), since the library store outlives routes.
 */
export function refreshLanguage() {
	refreshView();
	loadLibrary(true);
	if (library.extrasLoaded) loadLibraryExtras(true);
}

export function openChannelPicker(required = false) {
	ui.channelPickerRequired = required;
	ui.channelIdentities = [];
	ui.channelPickerOpen = true;
}

export function toggleSidebar() {
	ui.sidebarCollapsed = !ui.sidebarCollapsed;
	setWebPref('sidebar_collapsed', ui.sidebarCollapsed ? '1' : '0');
}

export type Toast = { msg: string; kind: 'info' | 'success' | 'error'; action?: ToastAction };
export type ToastAction = { label: string; run: () => void };

// A counter, not the toast itself: $state proxies the stored object, so `ui.toast === t` is never
// true and the toast would never clear. It also means a repeated message can't cut its own retry short.
let seq = 0;

function show(msg: string, kind: Toast['kind'], action?: ToastAction, ms?: number) {
	const id = ++seq;
	// The one chokepoint every `toast.error(String(e))` and every `playback-error` event goes
	// through, so a dead connection is worded once here instead of at forty call sites. Anything
	// that isn't a network failure (including every `t()` string passing through) is untouched.
	const text = needsAccount(msg) ? t('errors.needs_account') : msg;
	ui.toast = { msg: friendlyNetError(text, t('errors.unreachable')), kind, action };
	// One with a button stays long enough to reach it, and an error long enough to be read.
	setTimeout(
		() => {
			if (seq === id) ui.toast = null;
		},
		ms ?? (action || kind === 'error' ? 8000 : 2500)
	);
}

/** Sonner-shaped. Bare `toast(msg)` is a neutral notice; .success/.error pick the icon. */
export const toast = Object.assign((msg: string) => show(msg, 'info'), {
	info: (msg: string, action?: ToastAction, ms?: number) => show(msg, 'info', action, ms),
	success: (msg: string) => show(msg, 'success'),
	error: (msg: string) => show(msg, 'error')
});

export function openShare(item: BrowseItem) {
	ui.share = item;
}

export function openAddToPlaylist(song: SongItem) {
	openAddManyToPlaylist([song]);
}

/** The create-playlist dialog. `songs` go into the new playlist once it exists: the picker's
 *  "New playlist" row hands over whatever it was opened for. `title` fills the name box. */
export function openNewPlaylist(songs: SongItem[] = [], title?: string) {
	ui.newPlaylist = { songs, title };
}

async function addToOne(
	target: BrowseItem,
	songs: SongItem[],
	allowDuplicates: boolean
): Promise<{
	added: SongItem[];
	dupes: number;
	failure: string | null;
	/** The playlist isn't this account's to edit, and `failure` says so. */
	refused?: boolean;
	aborted: boolean;
}> {
	const local = api.isLocalPlaylist(target.id);
	const epoch = auth.epoch;
	let added: SongItem[] = [];
	let confirmed: SongItem[] = [];
	let failure: string | null = null;
	let refused = false;
	if (local) {
		const went = await api.addToLocalPlaylist(target.id, songs);
		if (epoch !== auth.epoch) {
			return { added: [], dupes: 0, failure: null, aborted: true };
		}
		added = songs.filter((_, i) => went[i]);
		confirmed = songs;
	} else {
		// YouTube refuses a track the playlist already holds, so only the ones it accepted get
		// counted and drawn: an optimistic row for a refused add is a row that can never be
		// removed (no setVideoId behind it) until the app restarts.
		for (const song of songs) {
			if (epoch !== auth.epoch) break;
			try {
				if (await api.addToPlaylist(target.id, song.video_id, allowDuplicates)) added.push(song);
				confirmed.push(song);
			} catch (e) {
				refused = e === api.PLAYLIST_NOT_EDITABLE;
				failure = refused
					? t('toasts.playlist_not_editable', { playlist: target.title })
					: String(e);
				break;
			}
		}
		// A switched account owns different caches. Stop the batch and never patch those.
		if (epoch !== auth.epoch) {
			return { added: [], dupes: 0, failure: null, aborted: true };
		}
	}
	if (epoch !== auth.epoch) {
		return { added: [], dupes: 0, failure: null, aborted: true };
	}
	const dupes = confirmed.length - added.length;
	// Every song, not just the accepted ones: a refusal means the playlist already holds it,
	// so its "saved" mark is right either way.
	noteSavedIn(target.id, confirmed.map((s) => s.video_id));
	// One song put in a list says it is liked; a whole album or list at once is only a copy.
	if (songs.length === 1 && added.length) void api.noteSoftLike(songs[0].video_id, 'playlist');
	if (added.length) {
		bumpLibraryTrackCount(target.id, added.length);
		notePlaylistAdd(target.id, added);
	}
	return { added, dupes, failure, refused, aborted: false };
}

/**
 * Add songs to a playlist, from the picker or the create dialog, and say what happened. One batch
 * at a time (`ui.addPending`), even after the picker has closed.
 *
 * A playlist on this machine takes the lot in one write, local files included. A YouTube one is a
 * request per song, sequential because a bulk selection can be thousands of rows.
 */
export async function addSongsToPlaylist(target: BrowseItem, songs: SongItem[]): Promise<void> {
	if (ui.addPending || !songs.length) return;
	const local = api.isLocalPlaylist(target.id);
	if (!local && songs.some((s) => api.isLocalId(s.video_id))) {
		toast.error(t('selection.local_playlist'));
		return;
	}
	ui.addPending = true;
	const epoch = auth.epoch;
	try {
		const res = await addToOne(target, songs, false);
		if (epoch !== auth.epoch || res.aborted) {
			toast.error(t('selection.account_changed'));
			return;
		}
		const playlist = target.title;
		const { added, dupes, failure } = res;
		if (res.refused && failure !== null && !added.length && !dupes) {
			toast.error(failure);
		} else if (failure !== null) {
			toast.error(
				t('selection.playlist_partial', {
					added: added.length,
					playlist,
					duplicates: dupes,
					remaining: songs.length - added.length - dupes,
					error: failure
				})
			);
		} else if (!added.length) {
			toast(
				dupes > 1
					? t('toasts.already_in_all', { count: dupes, playlist })
					: t('toasts.already_in', { playlist })
			);
		} else if (dupes) {
			toast.success(t('toasts.added_to_playlist_dupes', { count: added.length, playlist, dupes }));
		} else {
			toast.success(
				added.length > 1
					? t('toasts.added_songs', { count: added.length, playlist })
					: t('toasts.added_one', { playlist })
			);
		}
	} catch (e) {
		toast.error(String(e));
	} finally {
		ui.addPending = false;
	}
}

/**
 * Add songs to multiple playlists sequentially. 'skip' leaves duplicates to the playlist itself:
 * YouTube refuses them and a playlist on this machine never takes one. The savedIn index is not
 * asked, because it can still list a track that was removed on youtube.com.
 */
export async function addSongsToPlaylists(
	targets: BrowseItem[],
	songs: SongItem[],
	mode: 'skip' | 'anyway'
): Promise<void> {
	if (ui.addPending || !targets.length || !songs.length) return;
	if (targets.length === 1 && mode === 'skip') {
		await addSongsToPlaylist(targets[0], songs);
		return;
	}
	ui.addPending = true;
	const epoch = auth.epoch;
	const results: { target: BrowseItem; added: number; dupes: number }[] = [];
	try {
		for (const target of targets) {
			if (epoch !== auth.epoch) {
				toast.error(t('selection.account_changed'));
				return;
			}
			const local = api.isLocalPlaylist(target.id);
			if (!local && songs.some((s) => api.isLocalId(s.video_id))) {
				toast.error(t('selection.local_playlist'));
				return;
			}
			const res = await addToOne(target, songs, mode === 'anyway');
			if (epoch !== auth.epoch || res.aborted) {
				toast.error(t('selection.account_changed'));
				return;
			}
			if (res.failure !== null) {
				const done = results.length;
				toast.error(t('selection.playlists_partial', { done, total: targets.length, error: res.failure }));
				return;
			}
			results.push({ target, added: res.added.length, dupes: res.dupes });
		}
		const touched = results.filter((r) => r.added > 0);
		const dupesTotal = results.reduce((n, r) => n + r.dupes, 0);
		if (touched.length === 0) {
			toast(targets.length === 1 ? t('toasts.already_in', { playlist: targets[0].title }) : t('toasts.already_in_selected'));
		} else if (touched.length === 1) {
			const { target, added, dupes } = touched[0];
			const playlist = target.title;
			toast.success(
				dupes
					? t('toasts.added_to_playlist_dupes', { count: added, playlist, dupes })
					: added > 1
						? t('toasts.added_songs', { count: added, playlist })
						: t('toasts.added_one', { playlist })
			);
		} else {
			toast.success(
				dupesTotal
					? t('toasts.added_to_playlists_dupes', { count: touched.length, dupes: dupesTotal })
					: t('toasts.added_to_playlists', { count: touched.length })
			);
		}
	} catch (e) {
		toast.error(String(e));
	} finally {
		ui.addPending = false;
	}
}

/** Open the picker to add several tracks at once (e.g. a whole album). */
export function openAddManyToPlaylist(songs: SongItem[]) {
	if (ui.addPending) return;
	ui.addSongs = songs.length ? songs : null;
}

// Last successful add-to-playlist — the open playlist page appends these optimistically.
export const lastPlaylistAdd = $state({ playlistId: '', songs: [] as SongItem[], epoch: 0 });

// Last successful removal from a playlist made from somewhere that is *not* that playlist's page
// (the player's track menu). The open page drops the row on it instead of waiting for a refetch.
export const lastPlaylistRemove = $state({ playlistId: '', setVideoId: '', epoch: 0 });

export function notePlaylistRemove(playlistId: string, setVideoId: string) {
	lastPlaylistRemove.playlistId = playlistId;
	lastPlaylistRemove.setVideoId = setVideoId;
	lastPlaylistRemove.epoch++;
}

export function notePlaylistAdd(playlistId: string, songs: SongItem[]) {
	lastPlaylistAdd.playlistId = playlistId;
	// Strip per-context fields: set_video_id belongs to the source playlist, the queue markers to
	// the queue — none apply to the row's new home.
	lastPlaylistAdd.songs = songs.map((s) => ({
		...s,
		set_video_id: undefined,
		added_by: undefined,
		added_by_avatars: undefined,
		autoplay: undefined,
		suggested: undefined,
		queued: undefined,
		queued_end: undefined,
		queued_from: undefined
	}));
	lastPlaylistAdd.epoch++;
}

let started = false;
let onlineListenerRegistered = false;
if (typeof window !== 'undefined' && !onlineListenerRegistered) {
	onlineListenerRegistered = true;
	// Automatically retry failed karaoke when network connectivity returns
	window.addEventListener('online', () => {
		if (playback.karaoke && hasKaraokeError()) void retryKaraoke();
	});
}

/**
 * Wire the Tauri event listeners once and seed initial state. Returns a teardown fn.
 *
 * `mini` is the floating-widget window (mini.rs): it runs this same module, and the events are
 * emitted app-wide so it gets playback for free — but it has no library, no local tab, no account
 * menu and no Listen Together UI, so it skips those fetches rather than duplicating the app's.
 */
/** This window is the mini player. */
let isMini = false;

export function initApp(mini = false): () => void {
	isMini = mini;
	if (started) return () => {};
	started = true;
	let receivedEffects = false;
	const subs = [
		api.onPlaybackParams((p) => {
			receivedEffects = true;
			Object.assign(playback, p);
		}),
		api.onTrackOpening((n) => (playback.opening = n)),
		api.onNowPlaying((n) => {
			playback.now = n;
			playback.opening = null;
			// Nothing playing: nothing more to show.
			if (!n) return;
			// Without music videos on there is no picture, only its sound.
			if (!mini && showsVideos() && opensForVideo(pressedAt, n, Date.now())) np.open = true;
			pressedAt = null;
			playback.rating = n.rating ?? 'indifferent'; // the track's real rating when known
			syncKaraokeStatus();
			// Feeds Shortcuts recency. Every track start lands here, gapless advances included, so
			// it's the one hook that sees them all. Never count plays here: skips and the track
			// restored at launch land here too. Plays are counted in Rust, past the history
			// threshold (#497).
			pl.touchPick(personal, n.videoId);
			savePersonal();
			// Warm the music video now rather than when the view opens: the resolve is a round trip
			// to YouTube, and paid here it overlaps the track starting instead of the user's click.
			// Not in the mini player, which has no player view to show it in.
			if (!mini && showsVideos() && !prefs.nativeVideo && n.isVideo) videoUrlFor(n.videoId);
		}),
		api.onCoverFound((videoId, thumbnail) => {
			if (playback.now?.videoId === videoId) playback.now.thumbnail = thumbnail;
		}),
		// YouTube's own answer for a track whose row never stated one (issue #93). Into the
		// override map as well as the player bar: the same song is on screen as a list row too,
		// and `ratingOf` reads that map for every row that is not the playing one.
		api.onVideoReady((videoId) => (videoReady[videoId] = true)),
		api.onVideoQuality((videoId, height) => (videoHeights[videoId] = height)),
		api.onRating((videoId, rating) => {
			ratings[videoId] = rating;
			capOverrides(ratings);
			if (rating === 'like') noteSavedIn(api.LIKED_MUSIC_ID, [videoId]);
			else noteUnsavedFrom(api.LIKED_MUSIC_ID, videoId);
			if (playback.now?.videoId === videoId) playback.rating = rating;
		}),
		api.onHiddenChanged(loadHidden),
		api.onFollowed(({ channelId, name, on }) => {
			noteFollowed(channelId, on);
			const rest = library.subscriptions.filter((a) => a.id !== channelId);
			library.subscriptions = on ? [{ kind: 'artist', id: channelId, title: name }, ...rest] : rest;
			if (on) return;
			// Subscribed here, their card was kept under the id of their page.
			const cards = personal.saved.filter(
				(s) => s.kind === 'artist' && s.synced && (s.id === channelId || s.title === name)
			);
			for (const card of cards) noteLibrary(card, false);
		}),
		api.onAlbumSaved(({ id, title, cover, on }) => {
			const rest = library.albums.filter((a) => a.id !== id);
			const known = rest.length < library.albums.length;
			if (!on) {
				library.albums = rest;
				// One saved only on this computer is not the account's to take.
				if (pl.isSynced(personal, id)) noteLibrary({ kind: 'album', id, title }, false);
			} else if (!known && title) {
				library.albums = [{ kind: 'album', id, title, thumbnail: cover || undefined }, ...rest];
			}
		}),
		api.onQueueChanged((q) => {
			playback.queue = q;
			landRecent(q.sourceId);
		}),
		// The items did not change, so keep the array we already hold and patch the rest. Splice
		// the playing row back in: `start_current` backfills its duration and artists after the
		// stream resolves, and that repair rides on this event rather than a whole new queue.
		api.onQueueIndex((q) => {
			const items = playback.queue.items;
			if (q.current && items[q.currentIndex]) items[q.currentIndex] = q.current;
			playback.queue = {
				...playback.queue,
				items,
				currentIndex: q.currentIndex,
				shuffle: q.shuffle,
				repeat: q.repeat,
				sourceName: q.sourceName,
				sourceId: q.sourceId,
				prevTrack: q.prevTrack,
				autoplay: q.autoplay
			};
			landRecent(q.sourceId);
		}),
		api.onQueueAppended((q) => {
			const items = [...playback.queue.items, ...q.items];
			if (items.length !== q.len) {
				// Missed an event. Cheaper to refetch once than to guess at what we are missing.
				api.getQueue()
					.then((full) => (playback.queue = full))
					.catch(() => {});
				return;
			}
			playback.queue = {
				...playback.queue,
				items,
				currentIndex: q.currentIndex
			};
		}),
		api.onPosition((p) => {
			playback.position = p;
			playback.positionAt = performance.now();
		}),
		api.onDuration((d) => (playback.duration = d)),
		api.onPlaybackState((s) => (playback.paused = s === 'paused')),
		api.onVolume((v) => {
			// Not while our own drag is in flight: the echo is a value the pointer has already
			// moved past, and applying it would yank the thumb backwards mid-drag.
			if (volFrame !== null) return;
			// Muted from elsewhere (the global hotkey): remember the level, so unmuting here restores it.
			if (v === 0 && playback.volume > 0) preMute = playback.volume;
			playback.volume = v;
		}),
		api.onKaraoke((enabled) => {
			playback.karaoke = enabled;
			if (!enabled) {
				for (const k in karaokeByTrack) delete karaokeByTrack[k];
				for (const k in karaokeStreaming) delete karaokeStreaming[k];
				karaokeQueue.slots = [];
				syncKaraokeStatus();
			}
		}),
		api.onKaraokeQueue((e) => {
			karaokeQueue.slots = e.slots;
		}),
		api.onKaraokeStreaming((e) => {
			if (e.on) karaokeStreaming[e.videoId] = true;
			else delete karaokeStreaming[e.videoId];
			if (playback.now?.videoId === e.videoId) syncKaraokeStatus();
		}),
		api.onKaraokeStatus((e) => {
			const code: api.KaraokeErrorCode | undefined = e.code === 'incomplete_download' ? 'incomplete_download' : e.code ? 'failed' : undefined;
			// An error for no track in particular (karaoke itself stopped): fetch the reason.
			if (e.state === 'error' && !e.videoId) void refreshKaraokeAvailability();
			if (e.state === 'needs-model') {
				const m = e.model ?? karaokeSelection.model;
				if (karaokeModels[m]?.installed) {
					api.karaokeModelGet().then((sel) => {
						if (sel) karaokeSelection.model = sel;
					}).catch(() => {});
					api.karaokeModelStatus(m).then((st) => {
						if (st) karaokeModels[m].installed = st.installed;
					}).catch(() => {});
				} else {
					karaokeConsent.model = m;
					karaokeConsent.enableAfter = true;
					karaokeConsent.open = true;
				}
				if (!e.videoId) {
					karaokeStatus.state = e.state;
					karaokeStatus.progress = e.progress;
					karaokeStatus.code = code;
					return;
				}
			}
			if (e.videoId) {
				if (!karaokeByTrack[e.videoId]) {
					const keys = Object.keys(karaokeByTrack);
					if (keys.length >= 10) {
						delete karaokeByTrack[keys[0]];
						delete karaokeEtaStart[keys[0]];
					}
				}
				karaokeByTrack[e.videoId] = {
					state: e.state,
					progress: e.progress,
					code,
					etaSecs: e.state === 'preparing' ? karaokeEta(e.videoId, e.progress) : undefined
				};
				if (e.state !== 'preparing') delete karaokeEtaStart[e.videoId];
				if (playback.now?.videoId === e.videoId) {
					syncKaraokeStatus();
				}
			}
		}),
		api.onKaraokeModel((e) => {
			const m = e.model ?? karaokeConsent.model ?? karaokeSelection.model;
			const st = karaokeModels[m];
			if (!st) return;
			if (e.state === 'downloading') {
				st.downloading = true;
				st.downloaded = e.downloaded;
				st.total = e.total;
				st.error = undefined;
			} else if (e.state === 'ready') {
				st.installed = true;
				st.downloading = false;
				st.error = undefined;
				const enable = karaokeConsent.enableAfter;
				karaokeConsent.open = false;
				void (async () => {
					try {
						await api.karaokeModelSet(m);
						karaokeSelection.model = m;
						const status = await api.karaokeEngineStatus();
						applyKaraokeStatus(status);
						if (enable) {
							playback.karaoke = true;
							await api.setKaraoke(true);
						}
					} catch (err) {
						if (enable) {
							playback.karaoke = false;
						}
						toast.error(String(err));
					}
					karaokeConsent.enableAfter = false;
				})();
			} else if (e.state === 'error') {
				st.downloading = false;
				st.error = e.code;
			} else if (e.state === 'cancelled') {
				st.downloading = false;
				st.error = undefined;
				karaokeConsent.open = false;
				karaokeConsent.enableAfter = false;
				st.installed = false;
				st.downloaded = 0;
				st.downloading = false;
				st.error = undefined;
			}
		}),
		api.onPlaybackError((msg) => {
			pressedAt = null; // it is not going to start
			toast.error(msg);
		}),
		api.onPlaybackNotice((msg) => toast(noticeText(msg))), // auto-skipped an unplayable track
		api.onCoverError((msg) => toast.error(msg)), // playlist artwork YouTube wouldn't take
		api.onPlaylistToggled((e) => {
			if (e.added) {
				noteSavedIn(e.playlistId, [e.song.video_id]);
				if (!mini && e.playlistId !== api.LIKED_MUSIC_ID) {
					bumpLibraryTrackCount(e.playlistId, 1);
					notePlaylistAdd(e.playlistId, [e.song]);
				}
			} else {
				noteUnsavedFrom(e.playlistId, e.song.video_id);
				if (!mini && e.playlistId !== api.LIKED_MUSIC_ID) {
					bumpLibraryTrackCount(e.playlistId, -1);
					if (e.setVideoId) notePlaylistRemove(e.playlistId, e.setVideoId);
				}
			}
			if (e.playlistId === api.LIKED_MUSIC_ID) {
				invalidateCached(LIBRARY_SONGS_KEY);
			}
		}),
		api.onOwnScanned(forgetMissing),
		api.onOwnMoved((moved) => {
			if (pl.moveIds(personal, moved)) savePersonal();
		}),
		api.onLocalChanged(forgetLocal), // a local file turned out to be gone — drop it everywhere
		api.onAuthChanged((a) => {
			auth.account = a;
			resetLibraryForAccount();
			// Signing out doesn't empty the library: On Repeat and anything saved on this machine
			// are still there, and the backend answers both without touching YouTube.
			if (!mini) {
				loadLibrary(true);
				if (a.signedIn) loadLibraryExtras();
				loadSavedIndex();
			}
			if (!a.signedIn) {
				ui.channelPickerOpen = false;
				ui.channelPickerRequired = false;
				ui.channelIdentities = [];
			}
			clearCached();
			forgetPages();
			forgetAhead();
			auth.epoch++;
		}),
		api.onAccountSelectionRequired(() => openChannelPicker(true)),
		...(mini
			? []
			: [
					api.onAccountElsewhere(() =>
						api.openAccountProfile({ ...localStorage }).catch((e) => toast.error(String(e)))
					)
				]),
		api.onLoginError((msg) => toast.error(msg)),
		api.onLoginDone(() => toast.success(t('toasts.signed_in')))
	];
	const teardown = () => subs.forEach((u) => u.then((f) => f()));
	api.getQueue()
		.then((q) => (playback.queue = q))
		.catch(() => {});
	api.karaokeModelGet()
		.then((sel) => {
			if (sel) karaokeSelection.model = sel;
		})
		.catch(() => {});
	void refreshKaraokeModels();
	// The events above are fire-and-forget, and this window missed every one that already fired:
	// on a cold start the backend restores the queue before the UI subscribes, and the mini player
	// is created mid-song. Ask for the current state once rather than guessing at it.
	api.getPlayback()
		.then((s) => {
			if (!receivedEffects) {
				Object.assign(playback, { speed: s.speed, semitones: s.semitones, reverb: s.reverb });
			}
			playback.volume = s.volume; // before the guard below: the slider is stale either way
			if (playback.now) return; // a real now-playing event beat us to it
			playback.now = s.now;
			playback.rating = s.now?.rating ?? 'indifferent';
			playback.paused = s.paused;
			playback.position = s.position;
			playback.positionAt = performance.now();
			playback.duration = s.duration;
		})
		.catch(() => {});
	if (mini) return teardown;
	// A reload after a dead or hung web process leaves a notice in Rust (#807): this page may be
	// that reload, and a later one of the mini player's arrives as an event. Main only, so the
	// mini player's own reload does not take a notice it never shows.
	const takeRecovery = () =>
		api
			.takeWebRecovery()
			.then((r) => {
				if (r) ui.webRecovery = r;
			})
			.catch(() => {});
	subs.push(api.onWebRecovered(takeRecovery));
	takeRecovery();
	api.getSettings()
		.then((s) => {
			prefs.musicVideos = s.music_videos === 'true';
			prefs.nativeVideo = s.native_video === 'true';
			prefs.ambient = s.ambient_light === 'true';
			prefs.animatedCovers = s.animated_covers !== 'false';
			prefs.autoplay = s.autoplay !== 'false';
			prefs.djPro = s.dj_pro_offered === 'true';
			prefs.dj =
				s.dj_pro === 'true'
					? prefs.djPro
						? 'pro'
						: 'transition'
					: s.dj_transition === 'true'
						? 'transition'
						: 'off';
			prefs.songLink = s.share_song_link !== 'false';
			prefs.queueLocked = s.queue_locked === 'true';
			prefs.searchPaused = s.pause_search_history === 'true';
			prefs.dataSaver = s.data_saver === 'true';
			prefs.scrobbling = parseScrobbleConfig(s.lastfm_config).enabled;
			// Half of what the app shows is YouTube's own text, and Rust asks for it in the language
			// this setting holds (#274). It reads the setting at startup, before the SPA exists to
			// tell it anything, so the two disagree on a fresh install, on a language taken from the
			// system, and on the first launch after this shipped. Put it right and refetch: the pages
			// already on screen were painted in the stale language.
			if (s.locale !== currentLocale.id) {
				pushLocaleToRust(currentLocale.id).then(refreshLanguage);
			}
		})
		.catch(() => {});
	api.getAccount()
		.then((a) => {
			auth.account = a;
			if (a.signedIn && a.selectionRequired) {
				openChannelPicker(true);
				return;
			}
			loadLibrary();
			// Saved albums and artists too, rather than when the first card menu opens: that menu is
			// already on screen by the time they arrive, offering "Save to library" for albums the
			// account already holds (#364).
			if (a.signedIn) loadLibraryExtras();
			// The crawl behind this is the app's only bulk request, so it runs once here (and on a
			// sign-in), never on navigation. It settles into the background while the first page
			// paints from the stored index. Signed out there is no crawl, and the answer is the
			// playlists on this machine.
			loadSavedIndex();
		})
		// Without an answer the app would wait for one: the sign-in screen can still be used.
		.catch(() => (auth.account ??= { signedIn: false }));
	loadHidden();
	followSavedArtists().catch(() => {});
	// Seed the Listen Together state (server URL, any active room after a UI reload).
	return teardown;
}
