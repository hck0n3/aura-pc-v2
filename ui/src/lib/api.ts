// The UI's only door to Rust. context/11 UI contract — commands in, events out. The UI never
// touches YouTube; everything here is a Tauri command or event payload.
import { Channel, invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { TasteArtist } from './homehero';
import { currentLocale, t } from './i18n.svelte';

/** How the signed-in user rated a track (innertube `Rating`). The three states are mutually
 *  exclusive: liking a disliked track clears the dislike, and vice versa. */
export type Rating = 'like' | 'dislike' | 'indifferent';

/** One run of an artist line: its text, plus a channel id when that run links an artist. */
export interface ArtistRun {
	text: string;
	id?: string;
}

export interface SongItem {
	video_id: string;
	title: string;
	artists: string;
	/** Primary artist's channel browseId (`UC…`), when linked — makes the artist name navigable. */
	artist_id?: string;
	/** The artist line run by run — a collab links each name to its own page. Empty/absent when
	 * nothing is linked; render plain `artists` then. */
	artist_runs?: ArtistRun[];
	album?: string;
	/** Picked among the user's own music, on this computer or in their cloud: it plays from there. */
	own?: boolean;
	/** The album's browseId (`MPRE…`), when linked — makes the album navigable. */
	album_id?: string;
	/** Release year ("2025"), off the queue byline or the album page header (#664). */
	year?: string;
	duration?: string;
	/** Play count as YouTube abbreviates it ("53M"). Album, artist and search rows. */
	play_count?: string;
	thumbnail?: string;
	/** Item id within a playlist — present only on playlist tracks; needed to remove them. */
	set_video_id?: string;
	/** Collaborative playlists only: who added this track, and one avatar per person (several on a
	 * Taste Match row more than one member shares). */
	added_by?: string;
	added_by_avatars?: string[];
	/** When the track went into the playlist (unix seconds). Playlists on this machine only:
	 *  YouTube sends no such date for its own. */
	added_at?: number;
	/** The signed-in user's rating (absent when the response didn't say — same as 'indifferent'). */
	rating?: Rating;
	/** "Add to library" off the row's own menu, with a token for each direction. Absent on rows
	 *  YouTube sent no menu for, and on the ones built here (local files, On Repeat) — the menu hides the action rather than offering a dead one.
	 *  Library ▸ Songs is not Liked Music: this is a feedback write, not a rating. */
	library?: { in_library: boolean; add_token?: string; remove_token?: string };
	/** Queued to play next ("Play next") — the "Next in queue" block. */
	queued?: boolean;
	/** Appended by "Add to queue" — its own block at the tail of the queue. */
	queued_end?: boolean;
	/** The album/playlist either block was added from, for its heading in the queue panel. */
	queued_from?: string;
	/** Appended by autoplay radio continuation — drives the queue's "Autoplay" divider + badge. */
	autoplay?: boolean;
	/** Woven in by the smart mix: a new song, not one of the list's. Its value is the title of the
	 *  song of the list it goes with, or empty. */
	suggested?: string;
	/** YouTube flags the track explicit. Browse/search rows only: `/next` carries no badge, so a
	 *  radio- or autoplay-appended track arrives without it. */
	explicit?: boolean;
	/** This row links a music video rather than the audio track. */
	is_video?: boolean;
	/** The same song's other version (its music video, or back to the audio track), when YouTube
	 *  paired them. What the player view's Song/Video switch plays (#442). */
	counterpart?: string;
	/** One of the user's own YouTube Music uploads. Set by Rust and passed straight back on play:
	 *  only an authenticated client can stream one, and the row is where that is known. */
	is_upload?: boolean;
}

/** Where a song plays from. */
export type SongSource = 'cloud' | 'computer' | 'streaming';

export interface NowPlaying {
	videoId: string;
	title: string;
	artists: string;
	artistId?: string;
	/** The artist line run by run — links each artist of a collab separately. */
	artistRuns?: ArtistRun[];
	thumbnail?: string;
	duration?: string;
	album?: string | null;
	streamClient: string;
	/** Where it plays from. */
	source?: SongSource;
	/** Aura keeps a copy of it, from the cloud or from streaming. */
	downloaded?: boolean;
	/** The user's rating of the track (null if unknown). */
	rating?: Rating | null;
	/** YouTube's `musicVideoType` says this is a video upload, not the generated audio track.
	 *  Gates the player view's music-video mode. */
	isVideo?: boolean;
	/** A podcast episode: the transport offers speed and 15-second skips (#500). */
	isEpisode?: boolean;
	/** A broadcast on air: no length and nothing to seek, so a Live badge stands in for the bar (#424). */
	live?: boolean;
}

export type RepeatMode = 'off' | 'all' | 'one';

export interface QueueState {
	items: SongItem[];
	currentIndex: number;
	shuffle?: boolean;
	repeat?: RepeatMode;
	/** What seeded the queue (playlist/album title, "<song> Radio") — the "Next from" header. */
	sourceName?: string | null;
	/** The playlist the queue was started from, when it was one. What "Remove from this playlist"
	 *  in the player's track menu writes to; absent for radios and single songs. */
	sourceId?: string | null;
	/** Title of the track a click replaced this queue mid-play, for the panel's "Back to …" line.
	 *  Set only while `backToPrevious` would actually do something: at the head of the queue, with
	 *  a kept one behind it. */
	prevTrack?: string | null;
	/** The Autoplay setting. */
	autoplay?: boolean | null;
}

export interface Account {
	signedIn: boolean;
	name?: string | null;
	handle?: string | null;
	email?: string | null;
	thumbnail?: string | null;
	channelId?: string | null;
	canSwitch?: boolean;
	/** The cookie authenticated, but a multi-channel login is not complete until one is chosen. */
	selectionRequired?: boolean;
}

export interface AccountIdentity {
	/** Opaque, process-local selector. Raw delegated/data-sync ids stay in Rust. */
	selectionKey: string;
	name: string;
	handle?: string | null;
	email?: string | null;
	thumbnail?: string | null;
	channelId?: string | null;
	selected: boolean;
}

/** One saved Google account (multi-account). Display fields only — cookies stay in Rust. */
export interface SavedAccount {
	/** Opaque, process-local selector. */
	id: string;
	name?: string | null;
	handle?: string | null;
	email?: string | null;
	thumbnail?: string | null;
	/** The account whose session is currently driving requests. */
	active: boolean;
}

export interface BrowseItem {
	kind: 'song' | 'playlist' | 'album' | 'artist';
	/** videoId (song) or browseId (playlist/album/artist). */
	id: string;
	title: string;
	subtitle?: string;
	thumbnail?: string;
	/** "3:47" — song items from a list-style shelf only (card shelves don't carry one). */
	duration?: string;
	/** Song cards only: the track's album (`MPRE…`), what puts "Go to album" in its menus. */
	albumId?: string;
	/** Song cards only: the artist line run by run, so a card that gets played keeps its links. */
	artistRuns?: ArtistRun[];
	/** Play count as YouTube abbreviates it ("2.5B") — search song rows only. */
	playCount?: string;
	/** YouTube flags this track/album explicit. */
	explicit?: boolean;
	/** Song cards only: one of the user's own uploads. Carried into the SongItem `asSong` builds,
	 *  because that flag is what picks the login-only client chain when it plays. */
	isUpload?: boolean;
	/** Song cards only: a music video. */
	isVideo?: boolean;
	/** A broadcast on air (home's Live section): the card wears a Live badge. UI-only. */
	live?: boolean;
}

export interface HomeSection {
	title: string;
	/** Which of home's known sections this is (`HOME_KINDS`), in any language. Absent otherwise. */
	kind?: string;
	items: BrowseItem[];
	moreBrowseId?: string;
	moreParams?: string;
}
/** A mood/genre filter chip above the home feed; `params` re-fetches home filtered to it. */
export interface HomeChip {
	title: string;
	params: string;
}
export interface HomePage {
	chips: HomeChip[];
	sections: HomeSection[];
	continuation?: string;
}

/**
 * The On Repeat auto-playlist's synthetic browseId (mirrors `ON_REPEAT_ID` in state.rs). It routes
 * like any other playlist; the only thing the UI does differently is draw an icon cover, because
 * a playlist built from local play counts has no artwork of its own.
 */
export const ON_REPEAT_ID = 'AURA_ON_REPEAT';

/**
 * Liked Music's browseId. YouTube edits this one through the rating endpoint, not `edit_playlist`,
 * so it is never an add/remove/rename target: liking the song is the edit.
 */
export const LIKED_MUSIC_ID = 'VLLM';

/**
 * YouTube Music's own Library ▸ Songs, despite the name: the songs saved to the account's library.
 * It browses like a playlist (no header, no sort menu), so `getPlaylist` reads it and the Library
 * page's Songs tab pages through it with `getPlaylistMore`.
 */
export const LIBRARY_SONGS_ID = 'FEmusic_liked_videos';

/**
 * Local music (Rust `local.rs`). A file on disk is a song whose `video_id` is `LOCAL:<path>`, and
 * an album of them is a browseId `LOCALALBUM:<key>` — so local items ride every existing surface
 * (cards, queue, Shortcuts, the album page) and play with no network.
 */
export const LOCAL_SONG_PREFIX = 'LOCAL:';
export const LOCAL_ALBUM_PREFIX = 'LOCALALBUM:';
/** An artist on this disk. Renders through the album route: same page, no YouTube channel. */
export const LOCAL_ARTIST_PREFIX = 'LOCALARTIST:';
/**
 * A playlist kept on this machine, no account needed (#251; mirrors `LOCAL_PLAYLIST_PREFIX` in
 * state.rs). The playlist commands answer it from SQLite, so it rides the same route and the same
 * calls as a YouTube playlist, and can hold local files as well as YouTube tracks.
 */
export const LOCAL_PLAYLIST_PREFIX = 'LOCALPLAYLIST:';
export const isLocalPlaylist = (id: string | undefined | null): boolean =>
	!!id && id.startsWith(LOCAL_PLAYLIST_PREFIX);
/** A live radio station in the queue (mirrors `STATION_PREFIX` in live_radio.rs). */
export const isStationId = (id: string | undefined | null): boolean =>
	!!id && id.startsWith('RADIO:');
/**
 * A release YouTube Music has neither album nor playlist for, played from its songs there (Rust
 * `discography.rs`). It opens the album page; there is no YouTube album to share, save or start a
 * radio from.
 */
export const BUILT_ALBUM_PREFIX = 'AURA-REL:';
/** A playlist Apple Music or Spotify makes of an artist, its songs found on YouTube Music. */
export const STORE_LIST_PREFIX = 'AURA-LIST:';
export const isStoreList = (id: string | undefined | null): boolean =>
	!!id && id.startsWith(STORE_LIST_PREFIX);
/** Every liked song of an artist, as a playlist page (Rust `LIKED_BY_PREFIX`). */
const LIKED_BY_PREFIX = 'AURA-LIKED:';
export const likedById = (channel: string, name: string): string =>
	`${LIKED_BY_PREFIX}${channel}:${name}`;
export const isLikedBy = (id: string | undefined | null): boolean =>
	!!id && id.startsWith(LIKED_BY_PREFIX);
/** Anything with no YouTube item behind it: nothing to share, no radio, no account to save it to. */
export const isLocalId = (id: string | undefined | null): boolean =>
	!!id &&
	(id.startsWith(LOCAL_SONG_PREFIX) ||
		isStationId(id) ||
		id.startsWith(LOCAL_ALBUM_PREFIX) ||
		id.startsWith(LOCAL_ARTIST_PREFIX) ||
		id.startsWith(BUILT_ALBUM_PREFIX) ||
		id.startsWith(STORE_LIST_PREFIX) ||
		id.startsWith(LIKED_BY_PREFIX) ||
		id.startsWith(LOCAL_PLAYLIST_PREFIX) ||
		// A podcast episode's id is the address of its audio (podcast.rs).
		/^https?:\/\//i.test(id));

/** The orders YouTube itself can put a playlist in — everything in `SortKey` but our own `plays`. */
export type ServerSort = 'default' | 'newest' | 'oldest' | 'title' | 'artist' | 'album' | 'top';

export interface SortMenu {
	/** The order YouTube has this list in right now, when it is one we have a name for. */
	selected?: ServerSort;
	/**
	 * The choice is a write, so storing it makes YouTube Music and every other client follow.
	 * Playlists you own only: elsewhere the menu is view-only (Liked Music remembers the last order
	 * asked for anyway, someone else's playlist does not).
	 */
	editable: boolean;
}

/** One day bucket of the play history: YouTube's own heading plus that day's rows. */
export interface HistoryGroup {
	title: string;
	items: SongItem[];
}

export interface PlaylistPage {
	title?: string;
	subtitle?: string;
	thumbnail?: string;
	/** The playlist's own blurb, which the edit dialog prefills its description with. */
	description?: string;
	/** `PUBLIC` / `PRIVATE` / `UNLISTED`. Only playlists you own report it. */
	privacy?: string;
	/** Custom artwork picked on this machine; falls back to `thumbnail` when unset. */
	cover?: string;
	items: SongItem[];
	continuation?: string;
	/** True only when the signed-in user owns this playlist (rename/delete allowed). */
	owned: boolean;
	/** Collaboration is on: others can add to it, and each person may remove only what they added. */
	collaborative: boolean;
	/** A collaborative playlist the user was invited to, so may add to (not one only saved). */
	contributor: boolean;
	/** Absent on lists YouTube will not reorder: albums, its own radio mixes, On Repeat. */
	sortMenu?: SortMenu;
	/** YouTube's own suggestions shelf (`getPlaylistSuggestions`), on playlists you own under 100
	 *  tracks. The rest get suggestions all the same, from the playlist's radio. */
	suggestions?: string;
}
export interface PlaylistContinuation {
	items: SongItem[];
	continuation?: string;
}
/** One batch of suggestions; `refresh` swaps it for a fresh one. */
export interface PlaylistSuggestions {
	items: SongItem[];
	refresh?: string;
}

export interface ArtistCarousel {
	title: string;
	items: BrowseItem[];
	moreBrowseId?: string;
	moreParams?: string;
}
export interface SearchResults {
	top: BrowseItem[];
	songs: BrowseItem[];
	albums: BrowseItem[];
	artists: BrowseItem[];
	playlists: BrowseItem[];
}

/** Typeahead under a search field: query completions, then a few matching rows. */
export interface SearchSuggestions {
	queries: { text: string; /** One of the account's own past searches. */ history: boolean }[];
	items: BrowseItem[];
}

export interface AlbumPage {
	title?: string;
	artist?: string;
	artistId?: string;
	/** The artist line run by run — links each artist of a collaborative album separately. */
	artistRuns?: ArtistRun[];
	artistThumbnail?: string;
	subtitle?: string;
	secondSubtitle?: string;
	description?: string;
	thumbnail?: string;
	items: SongItem[];
	continuation?: string;
	/** The album itself is flagged explicit (the header wears the badge, not just some tracks). */
	explicit?: boolean;
	/** The album's audio playlist id (`OLAK5uy_…`) — autoplay's radio seed, and the save target. */
	playlistId?: string;
	/** Already saved to the signed-in user's library. */
	inLibrary: boolean;
	/** Card shelves under the tracks: other versions, more from the artist, related releases. */
	sections?: ArtistCarousel[];
	/** The album asked for is gone from YouTube and this is its re-release, under this id (#797). */
	movedTo?: string;
	/** A local album or artist: the same one on YouTube Music (Rust `local_web.rs`). */
	webId?: string;
	/** On such a page, the ids of the rows that play from the user's own files. */
	own?: string[];
}

export interface ArtistPage {
	name?: string;
	/** Wide hero/banner image from the page header. */
	thumbnail?: string;
	/** Round channel avatar. Only channels YouTube Music doesn't treat as artists have one. */
	avatar?: string;
	description?: string;
	subscribers?: string;
	monthlyListeners?: string;
	channelId: string;
	subscribed: boolean;
	topSongs: SongItem[];
	/** `VL…` playlist of all the artist's top songs, behind the shelf's "See all". */
	topSongsId?: string;
	sections: ArtistCarousel[];
}

// --- commands (context/11) -----------------------------------------------------------------
// `recordHistory` is true only for a query the user submitted: a signed-in search is written to the
// account's YouTube search history, so a typeahead preview must stay anonymous (#203).
export const search = (query: string, recordHistory = false) =>
	invoke<SongItem[]>('search', { query, recordHistory });
/** Video uploads only: covers, live sets and remixes with no official release. Empty when the
 *  "hide music videos" setting is on. */
export const searchVideos = (query: string) => invoke<SongItem[]>('search_videos', { query });
/** One song or video by id, title and art included (a pasted YouTube link). */
export const song = (videoId: string) => invoke<SongItem>('song', { videoId });
/** Unfiltered search → categorized sections. */
export const searchAll = (query: string, recordHistory = false) =>
	invoke<SearchResults>('search_all', { query, recordHistory });
/** The typeahead. Signed in, yet never written to search history: it's the request YTM's own
 *  search box sends on every keystroke. */
export const searchSuggestions = (query: string) =>
	invoke<SearchSuggestions>('search_suggestions', { query });
/** The same out of what was searched on this computer, with nothing to wait for. */
export const searchPredictions = (query: string) =>
	invoke<SearchSuggestions>('search_predictions', { query });
/** Only words, from YouTube's search box, for when YouTube Music does not answer. */
export const searchCompletions = (query: string) =>
	invoke<SearchSuggestions>('search_completions', { query });
/** The photo or cover of what a suggestion names. */
export interface SuggestionPicture {
	url: string;
	artist: boolean;
}
export const suggestionPicture = (text: string) =>
	invoke<SuggestionPicture | null>('suggestion_picture', { text });
/** Filtered "Show more" card search for one category (albums / artists / playlists). */
/** `asked`: the user searched for this and is waiting for it (see the Rust command). */
export const searchCards = (
	query: string,
	category: 'albums' | 'artists' | 'playlists',
	asked = false
) => invoke<BrowseItem[]>('search_cards', { query, category, asked });
export const play = (item: SongItem) => invoke<void>('play', { item });
/** `start` (seconds) opens the track that far in, for a timecode link. */
export const playIndex = (index: number, start?: number) =>
	invoke<void>('play_index', { index, start });
/** Play the current track's `counterpart` from the same position. Resolves once it plays. */
export const switchVersion = () => invoke<void>('switch_version');
/** Remove an upcoming track from the queue. */
export const removeFromQueue = (index: number) => invoke<void>('remove_from_queue', { index });
/** Drag-to-reorder: move the upcoming queue item at `from` to index `to` (both past the playing
 * track — the history and the playing row don't move). */
export const moveInQueue = (from: number, to: number) =>
	invoke<void>('move_in_queue', { from, to });
/**
 * "Play next": insert tracks right behind the playing one, behind any earlier "Play next" adds.
 * `from` is the album/playlist they came from.
 */
export const playNext = (items: SongItem[], from?: string) =>
	invoke<void>('play_next', { items, from });
/**
 * "Add to queue": the tracks go at the tail of the queue, behind the rest of the playing album or
 * playlist and anything added before, ahead of autoplay (#369). On a radio they go ahead of the
 * generated tracks instead. `continuation` is the source page's next-page token: the backend walks
 * the rest of a long playlist into the queue in the background.
 */
export const addToQueue = (items: SongItem[], from?: string, continuation?: string) =>
	invoke<void>('add_to_queue', { items, from, continuation });
/** Clear every upcoming track added by hand, with Play next or Add to queue. */
export const clearQueued = () => invoke<void>('clear_queued');
export const nextTrack = () => invoke<void>('next_track');
export const prevTrack = () => invoke<void>('prev_track');
/** Put back the queue a click replaced, at the track and position it was left at. Previous does
 *  this too, but only from the top of a track. */
export const backToPrevious = () => invoke<void>('back_to_previous');
export const toggleShuffle = () => invoke<void>('toggle_shuffle');
export const setRepeat = (mode: RepeatMode) => invoke<void>('set_repeat', { mode });
export const togglePause = () => invoke<void>('toggle_pause');
export const seek = (position: number) => invoke<void>('seek', { position });
/** The sleep timer (sleep.rs). `endsAt` is Unix ms. */
export type SleepTimer = { mode: 'off' } | { mode: 'time'; endsAt: number } | { mode: 'song' };
/** `minutes` starts it (`extend` adds to the one running), `afterSong` stops with the song that is
 *  playing, and an empty request turns it off. */
export type SleepRequest = { minutes?: number; extend?: boolean; afterSong?: boolean };
export const getSleepTimer = () => invoke<SleepTimer>('sleep_timer');
export const setSleepTimer = (args: SleepRequest) => invoke<SleepTimer>('set_sleep_timer', args);
export const onSleepTimer = (cb: (s: SleepTimer) => void): Promise<UnlistenFn> =>
	listen<SleepTimer>('sleep-timer', (e) => cb(e.payload));
/** The song's animated album cover as an mp4, empty when it has none. */
export const animatedCover = (args: {
	title: string;
	artists: string;
	album?: string;
	videoId: string;
	/** The screen has more pixels than the picture's size says. */
	sharp: boolean;
}) => invoke<ArrayBuffer>('animated_cover', args);
/** The moving picture of the artist whose photo stands in for the playing song's cover, empty for a song with a cover. */
export const animatedStandIn = (videoId: string, sharp: boolean) =>
	invoke<ArrayBuffer>('animated_stand_in', { videoId, sharp });
/** The artist's moving picture as an mp4, empty when they have none (Rust `canvas.rs`). */
export const animatedArtist = (artist: string) =>
	invoke<ArrayBuffer>('animated_artist', { artist });
/** What moves behind "Tu sonido de hoy", asked for in one go (Rust `canvas.rs`, `animated_day`). */
export type DayMotion = {
	/** The day's artist's `UC…`, when the photo is theirs. */
	channel?: string;
	artist: string;
	/** What their page lists, to tell them from a namesake. */
	titles: string[];
	/** The song that opens the mix: its album's cover moves when the artist has nothing. */
	lead?: { title: string; artists: string; album?: string };
};
/** That picture as an mp4, empty when there is none. */
export const animatedDay = (day: DayMotion) => invoke<ArrayBuffer>('animated_day', day);
export const setVolume = (volume: number) => invoke<void>('set_volume', { volume });
export const setKaraoke = (enabled: boolean) => invoke<void>('set_karaoke', { enabled });
/** Microsoft's permalink for the latest x64 VC++ runtime (karaoke's ONNX Runtime needs >= 14.44). */
export const VC_REDIST_URL = 'https://aka.ms/vc14/vc_redist.x64.exe';
export type KaraokeDevice = 'auto' | 'cpu' | 'gpu';
export type KaraokeModelId = 'light' | 'balanced' | 'best';

export interface ModelStatus {
	installed: boolean;
	downloading: boolean;
	sizeBytes: number;
	path?: string;
	model?: KaraokeModelId;
}
export type KaraokeUnavailableReason =
	| 'not_installed'
	| 'corrupt'
	| 'vc_runtime'
	| 'load_failed'
	| 'proxy'
	| 'stopped';
export type KaraokeErrorCode = 'incomplete_download' | 'failed';
export interface KaraokeEngineStatus {
	enabled: boolean;
	modelInstalled: boolean;
	cacheBytes: number;
	/** From the last attempt to turn karaoke on; nothing is probed just to answer. */
	availability: 'ready' | 'needs-model' | 'unavailable';
	reason?: KaraokeUnavailableReason;
	processor?: 'gpu' | 'cpu';
	device: KaraokeDevice;
	gpuSupported: boolean;
	/** Windows only: elsewhere Auto could only ever mean the processor. */
	autoSupported: boolean;
	model?: KaraokeModelId;
}
export interface KaraokeStatusEvent {
	videoId: string;
	state: 'off' | 'needs-model' | 'preparing' | 'ready' | 'error' | 'too-long';
	progress?: number;
	code?: KaraokeErrorCode;
	message?: string;
	model?: KaraokeModelId;
}
export interface KaraokeQueueSlot {
	videoId: string;
	state: 'ready' | 'preparing' | 'queued' | 'error';
	progress?: number;
}
export interface KaraokeQueueEvent {
	slots: KaraokeQueueSlot[];
}
export type KaraokeModelErrorCode = 'network' | 'verify' | 'disk' | 'failed';

export type KaraokeModelEvent =
	| { model: KaraokeModelId; state: 'downloading'; downloaded: number; total: number }
	| { model: KaraokeModelId; state: 'ready' }
	| { model: KaraokeModelId; state: 'cancelled' }
	| { model: KaraokeModelId; state: 'error'; code: KaraokeModelErrorCode }
	| { model: KaraokeModelId; state: 'deleted' };

export const karaokeModelStatus = (model?: KaraokeModelId) => invoke<ModelStatus>('karaoke_model_status', model ? { model } : {});
export const karaokeModelDownload = (model: KaraokeModelId) => invoke<void>('karaoke_model_download', { model });
export const karaokeModelCancel = () => invoke<void>('karaoke_model_cancel');
export const karaokeModelDelete = (model: KaraokeModelId) => invoke<void>('karaoke_model_delete', { model });
export const karaokeModelGet = () => invoke<KaraokeModelId>('karaoke_model_get');
export const karaokeModelSet = (model: KaraokeModelId) => invoke<KaraokeModelId>('karaoke_model_set', { model });
export const karaokeDeviceGet = () => invoke<KaraokeDevice>('karaoke_device_get');
export const karaokeDeviceSet = (device: KaraokeDevice) => invoke<KaraokeDevice>('karaoke_device_set', { device });
export const karaokeEngineStatus = () => invoke<KaraokeEngineStatus>('karaoke_engine_status');
export const karaokeClearCache = () => invoke<void>('karaoke_clear_cache');
export const karaokeCacheLimitMb = () => invoke<number>('karaoke_cache_limit_mb');
export const karaokeSetCacheLimitMb = (mb: number) => invoke<number>('karaoke_set_cache_limit_mb', { mb });
export const karaokeRetryFailed = (): Promise<void> => invoke<void>('karaoke_retry_failed');
export interface Reverb {
	enabled: boolean;
	preset: number;
	dry: number;
	wet: number;
	decay: number;
	preDelay: number;
	damping: number;
	reflections: number;
}
// Lives with the presets, which a Node self-check imports without this module's Tauri imports.
export { DEFAULT_REVERB } from './effect-presets';
/** Session-only tempo, pitch, and independent reverb controls. */
export const setPlaybackParams = (speed: number, semitones: number, reverb: Reverb) =>
	invoke<void>('set_playback_params', { speed, semitones, reverb });
export const onPlaybackParams = (cb: (p: { speed: number; semitones: number; reverb: Reverb }) => void) =>
	listen<{ speed: number; semitones: number; reverb: Reverb }>('playback-params', (e) => cb(e.payload));
export const getQueue = () => invoke<QueueState>('get_queue');
/** A `auravideo://` URL for the track's music video, or null when there isn't one. `maxHeight`
 *  caps the picture at what the box on screen can actually show. The bytes are proxied through
 *  Rust; the webview never sees a googlevideo URL. */
export const videoStream = (videoId: string, maxHeight: number) =>
	invoke<string | null>('video_stream', { videoId, maxHeight });

/** Drop the backend's memory of this track's video URL, after the element failed to load it. */
export const forgetVideoStream = (videoId: string) =>
	invoke<void>('forget_video_stream', { videoId });

/** What the quality menu offers for a music video. `chosen` is 0 for automatic. `fixed`: a video
 *  that only comes one way (downloaded, or a podcast's). */
export type VideoQualities = { chosen: number; heights: number[]; fixed: boolean };
export const videoQualities = (videoId: string) =>
	invoke<VideoQualities>('video_qualities', { videoId });

/** Linux and Windows: where the page's hole for the music video is (`[x, y, w, h]`, CSS pixels,
 *  relative to the viewport), or null when there is none. mpv draws the picture there, under the
 *  webview. Resolves whether the picture is up; `false` for a rect means it never will be (no
 *  surface), so fall back to the `<video>` element. `dpr` carries the page zoom to Windows. */
export const nativeVideoRect = (rect: [number, number, number, number] | null) =>
	invoke<boolean>('native_video_rect', { rect, dpr: devicePixelRatio, vw: innerWidth });

/** Linux and Windows: the newest small frame of mpv's picture other than `after`, for the ambient
 *  light, as `[seq, w, h]` little-endian u32s and then RGBA rows bottom-up. Empty when there is no
 *  new one (Linux waits a quarter second for it). Asking is also what keeps Rust grabbing them
 *  (nativevideo.rs; on Windows each ask is one grab, nativevideo_windows.rs).
 *  An ArrayBuffer, except once Tauri has fallen back from its custom protocol to postMessage (it
 *  does for the rest of the page's life after any IPC fetch fails): raw bytes then arrive as a
 *  plain array of numbers. */
export const ambientFrame = (after: number) =>
	invoke<ArrayBuffer | number[]>('ambient_frame', { after });

/** What the event stream already reported, for a webview that started after it did. */
export interface PlaybackSnapshot {
	speed: number;
	semitones: number;
	reverb: Reverb;
	now: NowPlaying | null;
	paused: boolean;
	position: number;
	duration: number;
	/** The level restored from last run (or the one another window already set). */
	volume: number;
}
export const getPlayback = () => invoke<PlaybackSnapshot>('get_playback');

// --- settings (context/11) -----------------------------------------------------------------
export const getSettings = () => invoke<Record<string, string>>('get_settings');
export const setSetting = (key: string, value: string) =>
	invoke<void>('set_setting', { key, value });
/** Streamable client keys for the "disabled clients" setting. */
export const getStreamClients = () => invoke<string[]>('get_stream_clients');
/** Wipe both cache tiers (URL cache + mpv on-disk audio cache). */
export const clearCaches = () => invoke<void>('clear_caches');
/** Bytes on disk by kind, for Settings > Data & storage (#705). */
export type StorageUsage = Record<'library' | 'audio' | 'karaoke' | 'models' | 'web' | 'other', number>;
export const storageUsage = () => invoke<StorageUsage>('storage_usage');
/** Set the app icon to a PNG the user picked, or restore the bundled one with `null` (#173). */
export const setAppIcon = (path: string | null) => invoke<void>('set_app_icon', { path });
/** Path to the custom app icon, granted to the asset protocol. `null` when the bundled one is in use. */
export const appIconPath = () => invoke<string | null>('app_icon_path');

/** Grant the webview a URL for one font file the user picked, so `@font-face` can load it. */
export const allowFontFile = (path: string) => invoke<void>('allow_font_file', { path });

// --- global hotkeys -------------------------------------------------------------------------
export interface HotkeysConfig {
	enabled: boolean;
	bindings: Record<string, string>;
	target_playlist_id?: string | null;
	target_playlist_name?: string | null;
	notify_playlist_toggle?: boolean;
}

export interface HotkeyRegisterResult {
	success: boolean;
	config: HotkeysConfig;
	errors: Record<string, string>;
}

export const getGlobalHotkeys = () => invoke<HotkeysConfig>('get_global_hotkeys');
/** Null off Wayland. `program` is what a desktop key binding runs with `--hotkey <action>`. */
export const globalHotkeysOnWayland = () =>
	invoke<{ program: string; hyprland: boolean } | null>('global_hotkeys_on_wayland');
export const setGlobalHotkeys = (config: HotkeysConfig) =>
	invoke<HotkeyRegisterResult>('set_global_hotkeys', { config });
export const resetGlobalHotkeys = () => invoke<HotkeyRegisterResult>('reset_global_hotkeys');

/** One published release: the GitHub release description, verbatim markdown. */
export interface ReleaseNote {
	version: string;
	/** `YYYY-MM-DD` */
	date: string;
	body: string;
	/** A beta. */
	prerelease: boolean;
}
/** Changelog for Settings > About, from the GitHub releases API (cached in Rust per run). */
export const releaseNotes = () => invoke<ReleaseNote[]>('release_notes');
/** False on Linux builds that aren't the AppImage (.rpm, the AUR package): they update through the
 *  package manager, so the UI offers a download link instead of an install button. */
export const canSelfUpdate = () => invoke<boolean>('can_self_update');
/** A system notification about an update, shown only while no Aura window has focus. */
export const notifyUpdate = (title: string, body: string) => invoke<void>('notify_update', { title, body });

/** The updater plugin's `check()` against the beta channel's manifest, as the metadata the
 *  plugin's `Update` class is built from. `null` when this build is what the channel offers. */
export const checkBetaUpdate = () =>
	invoke<ConstructorParameters<typeof import('@tauri-apps/plugin-updater').Update>[0] | null>(
		'check_beta_update'
	);
/** Open an http(s) link in the real browser, never in the webview itself. */
export const openExternal = (url: string) => invoke<void>('open_external', { url });
/** The source of this very build. */
export const sourceUrl = () => invoke<string>('source_url');
/** Real quit (not close-to-tray). Same path as the tray's Quit item. */
export const quitApp = () => invoke<void>('quit_app');

/** Environment + the redacted tail of `aura.log`, for pasting into a bug report. */
export const diagnostics = () => invoke<string>('diagnostics');
/** Just the environment block, for prefilling the GitHub bug form. */
export const diagnosticsSummary = () => invoke<string>('diagnostics_summary');
/** The same text, written to a path the user picked in a save dialog. */
export const saveDiagnostics = (path: string) => invoke<void>('save_diagnostics', { path });

// --- auth (context/15) ---------------------------------------------------------------------
export const getAccount = () => invoke<Account>('get_account');
export const getAccountIdentities = () =>
	invoke<AccountIdentity[]>('get_account_identities');
export const switchAccount = (selectionKey: string) =>
	invoke<Account>('switch_account', { selectionKey });
export const signOut = () => invoke<void>('sign_out');
/**
 * Open the in-app Google sign-in webview (context/15 Path A). Result arrives via onAuthChanged.
 * With `addAccount`, Google's AddSession screen is used so a second account can be added even
 * while the webview already holds a Google session.
 */
export const loginWebview = (addAccount = false) => invoke<void>('login_webview', { addAccount });
/** Saved Google accounts for the account menu (display fields only). */
export const getGoogleAccounts = () => invoke<SavedAccount[]>('get_google_accounts');
/** Activate a saved account without a Google re-login. Fails if its stored session expired. */
export const switchGoogleAccount = (id: string) =>
	invoke<Account>('switch_google_account', { id });
/** Delete a saved account; removing the active one signs out. */
export const removeGoogleAccount = (id: string) => invoke<void>('remove_google_account', { id });

// --- mini player (Rust mini.rs) ---------------------------------------------------------------
/** Hide the app to the tray and open the floating widget (a second window running this same SPA). */
export const openMini = () => invoke<void>('open_mini');
/** Close the widget and bring the app back. */
export const closeMini = () => invoke<void>('close_mini');
/** Shrink the widget to its compact size, or back (#301). Remembered for the next open. */
export const setMiniCompact = (compact: boolean) => invoke<void>('set_mini_compact', { compact });

// --- browse / library (context/08) ---------------------------------------------------------
/** `params` is a `HomeChip.params` token — omit for the unfiltered feed. */
export const getHome = (params?: string) => invoke<HomePage>('get_home', { params });
/** Home's Live section: broadcasts on air from official artist channels, most watched first (#424). */
export const getLiveNow = () => invoke<BrowseItem[]>('get_live_now');
export const getHomeMore = (token: string) => invoke<HomePage>('get_home_more', { token });

/**
 * On Repeat is the app's own playlist (Rust builds it from this machine's play counts), so its
 * title and subtitle are our English rather than YouTube's, and Rust cannot translate them: the
 * UI language lives in the webview's localStorage and never reaches it. Relabelled here, on the
 * way in, because every surface that draws the tile reads it from one of these two calls.
 */
const relabelOnRepeat = (item: BrowseItem): BrowseItem =>
	item.id !== ON_REPEAT_ID
		? item
		: {
				...item,
				title: t('library.on_repeat'),
				// The count is Rust's leading number ("20 songs"); left alone if it ever isn't.
				subtitle: Number.isNaN(parseInt(item.subtitle ?? '', 10))
					? item.subtitle
					: t('library.songs_count', { count: parseInt(item.subtitle!, 10) })
			};

/** What Rust says of the music on this machine in its own English ("Drake • 2 songs"). YouTube's
 *  own texts come in the app's language already. */
export const worded = (text: string): string =>
	text
		.split(' • ')
		.map((part) => {
			const songs = /^(\d+) songs?$/.exec(part);
			if (songs) return t('library.songs_count', { count: Number(songs[1]) });
			if (part === 'Various artists') return t('library.various_artists');
			if (part === 'On this device') return t('library.on_this_device');
			if (part === 'In your cloud') return t('library.in_your_cloud');
			const long = /^(?:(\d+) hours?)?(?:, )?(?:(\d+) minutes?)?$/.exec(part);
			if (!long?.[0]) return part;
			const unit = (n: string, unit: string) =>
				new Intl.NumberFormat(currentLocale.id.replace('_', '-'), {
					style: 'unit',
					unit,
					unitDisplay: 'long'
				}).format(Number(n));
			return [long[1] && unit(long[1], 'hour'), long[2] && unit(long[2], 'minute')]
				.filter(Boolean)
				.join(', ');
		})
		.join(' • ');
const wordedCard = (item: BrowseItem): BrowseItem =>
	item.subtitle ? { ...item, subtitle: worded(item.subtitle) } : item;
const wordedPage = <
	T extends {
		subtitle?: string | null;
		second_subtitle?: string | null;
		secondSubtitle?: string | null;
	}
>(
	page: T
): T => ({
	...page,
	subtitle: page.subtitle && worded(page.subtitle),
	second_subtitle: page.second_subtitle && worded(page.second_subtitle),
	secondSubtitle: page.secondSubtitle && worded(page.secondSubtitle)
});

/** Same reason as On Repeat: Rust's "12 songs" on a playlist kept on this machine. */
const relabelLocal = (item: BrowseItem): BrowseItem => {
	// The likes made with no account; with one, YouTube names its own list.
	if (item.title === 'Liked Music' && /^\d+ songs$/.test(item.subtitle ?? ''))
		return { ...wordedCard(item), title: t('import.liked_songs') };
	if (!isLocalPlaylist(item.id)) return relabelOnRepeat(item);
	const count = parseInt(item.subtitle ?? '', 10);
	if (Number.isNaN(count)) return item;
	return {
		...item,
		subtitle:
			count === 1
				? t('library.local_playlist_subtitle_one')
				: t('library.local_playlist_subtitle', { count })
	};
};

/** Every playlist in the library: On Repeat, the ones on this machine, then the account's. */
export const getLibrary = () =>
	invoke<BrowseItem[]>('get_library').then((items) => items.map(relabelLocal));
/** Just the playlists on this machine. SQLite only, so it answers offline and signed out. */
export const getLocalPlaylists = () =>
	invoke<BrowseItem[]>('local_playlists').then((items) => items.map(relabelLocal));
export const getLibraryAlbums = () => invoke<BrowseItem[]>('get_library_albums');
export const getLibraryArtists = () => invoke<BrowseItem[]>('get_library_artists');
/** Library ▸ Artists ▸ Subscriptions: the channels the account subscribes to. */
export const getLibrarySubscriptions = () => invoke<BrowseItem[]>('get_library_subscriptions');
/**
 * The account's YouTube Music play history, in YouTube's own day buckets (Today, Yesterday, …).
 * Empty when signed out.
 */
/** What was played on this machine, newest first; it needs no account. */
export const listenLog = () => invoke<{ playedAt: number; song: SongItem }[]>('listen_log');
export const getHistory = () => invoke<HistoryGroup[]>('get_history');
/**
 * `sort` asks YouTube to order the tracks; omit it to get whatever order the account already has
 * the list in, which is the one a fresh visit wants (it is what YouTube Music would show).
 */
export const getPlaylist = (id: string, sort?: ServerSort, desc?: boolean) =>
	invoke<PlaylistPage>('get_playlist', { id, sort, desc }).then((page) =>
		id !== ON_REPEAT_ID
			? page.title === 'Liked Music' && /^\d+ songs$/.test(page.subtitle ?? '')
				? { ...wordedPage(page), title: t('import.liked_songs') }
				: wordedPage(page)
			: {
					...page,
					title: t('library.on_repeat'),
					subtitle: t('library.on_repeat_subtitle', { count: page.items.length })
				}
	);
/**
 * Store a sort order on a playlist, so YouTube Music and every other client show it the same way.
 * Only for a list whose `sortMenu.editable` is true.
 */
export const setPlaylistSort = (playlistId: string, sort: ServerSort) =>
	invoke<void>('set_playlist_sort', { playlistId, sort });
/** With `total` (the playlist's track count) it fetches several pages at once, for a walk that wants
 *  the whole list. Without it, one page. */
export const getPlaylistMore = (token: string, total?: number) =>
	invoke<PlaylistContinuation>('get_playlist_more', { token, total });
/** `token` is `PlaylistPage.suggestions`, the last batch's `refresh`, or nothing at all. */
export const getPlaylistSuggestions = (playlistId: string, token?: string) =>
	invoke<PlaylistSuggestions>('get_playlist_suggestions', { playlistId, token });
/** Turned down for that list only, until it is undone. */
export const suggestionRejected = (playlistId: string, videoId: string) =>
	invoke<void>('suggestion_rejected', { playlistId, videoId });
export const suggestionForgiven = (playlistId: string, videoId: string) =>
	invoke<void>('suggestion_forgiven', { playlistId, videoId });
/** On screen today: another day they come after the ones not seen yet. */
export const suggestionsSeen = (playlistId: string, videoIds: string[]) =>
	invoke<void>('suggestions_seen', { playlistId, videoIds });
/**
 * videoId → the ids of the playlists you own that hold it. Read straight from local SQLite, so it
 * answers instantly and is empty until `syncPlaylistIndex` has filled it in at least once.
 */
export const playlistIndex = () => invoke<Record<string, string[]>>('playlist_index');
/**
 * Re-walk your own playlists and answer with the rebuilt map. Skips the crawl while the stored one
 * is still inside its window, so calling this on every launch is cheap.
 */
export const syncPlaylistIndex = () => invoke<Record<string, string[]>>('sync_playlist_index');
/** The library playlists the last `syncPlaylistIndex` crawl found you can't edit: saved ones that
 *  belong to someone else. Empty until that crawl has run. */
export const readonlyPlaylists = () => invoke<string[]>('readonly_playlists');
/**
 * videoId → times played, from the local listening history, over the trailing window On Repeat uses
 * (a month). A videoId that isn't in the map has not been played inside the window.
 */
export const getPlayCounts = () => invoke<Record<string, number>>('play_counts');

/** The stats page's lists (#396): times played and seconds heard, inside the window. */
export interface TopSong {
	song: SongItem;
	plays: number;
	secs: number;
}
export interface TopArtist {
	name: string;
	/** Their channel (`UC…`) or a local artist (`LOCALARTIST:…`); null when the credit links none. */
	id: string | null;
	/** The cover of their most-heard song, for when there's no photo. */
	thumbnail: string | null;
	plays: number;
	secs: number;
}
export interface TopAlbum {
	id: string;
	title: string;
	artist: string;
	thumbnail: string | null;
	plays: number;
	secs: number;
}
/** Everything the stats page shows for one window, counted on this device. */
export interface ListeningStats {
	secs: number;
	/** Seconds in the window of the same length just before this one; null for all time. */
	prevSecs: number | null;
	plays: number;
	songs: number;
	/** Songs played for the first time ever inside the window. */
	newSongs: number;
	artists: number;
	/** Seconds per local day (`2026-10-17`), oldest first, days with nothing left out. */
	days: [string, number][];
	/** Seconds per local weekday (0 = Sunday) and hour: `hours[day * 24 + hour]`. */
	hours: number[];
	topSongs: TopSong[];
	topArtists: TopArtist[];
	topAlbums: TopAlbum[];
	/** The first song heard in the window and when (unix secs). The Recap opens on it. */
	firstSong: { song: SongItem; at: number } | null;
	/** Unix secs of the oldest play on record; null when nothing has been counted yet. */
	firstAt: number | null;
	/** Days in a row with a play, up to today, and the longest run ever. Whole history. */
	streak: number;
	bestStreak: number;
}
/** `since`: unix secs where the window starts, 0 for all time. It ends at `until`, or now. `top`:
 *  how many top songs to answer (10 by default, at most 100). */
export const listeningStats = (since: number, until?: number, top?: number) =>
	invoke<ListeningStats>('listening_stats', { since, until, top });
/** The Recap's listening clock: the three songs played most in `[since, until)` at a local hour
 *  from `from` up to `to` (round past midnight when `from` is the larger). */
export const recapHourSongs = (since: number, until: number, from: number, to: number) =>
	invoke<TopSong[]>('recap_hour_songs', { since, until, from, to });
/** The Recap's song of the year, day by day: its plays per local day (`2026-10-17`) in
 *  `[since, until)`, oldest first, days without one left out. */
export const recapSongDays = (videoId: string, since: number, until: number) =>
	invoke<[string, number][]>('recap_song_days', { videoId, since, until });
/** The Recap's share card (a PNG) through a save dialog; `false` when it was cancelled. */
export const saveRecapCard = (png: Uint8Array, name: string) =>
	invoke<boolean>('save_recap_card', png, { headers: { 'x-file-name': encodeURIComponent(name) } });
/** The Recap's share card onto the clipboard as an image. */
export const copyRecapCard = (png: Uint8Array) => invoke<void>('copy_recap_card', png);
/** The Recap's soundtrack: `videoId` from `at` seconds on a preview player of its own, which no
 *  queue, stat, scrobble or watch history sees. */
export const previewPlay = (videoId: string, isUpload: boolean, durationSecs: number, at: number) =>
	invoke<void>('preview_play', { videoId, isUpload, durationSecs, at });
export const previewStop = () => invoke<void>('preview_stop');
/** The soundtrack's own level, 0-100. The main player's volume is left alone. */
export const previewVolume = (volume: number) => invoke<void>('preview_volume', { volume });
/** The `limit` most played artists of all time, on the stats page's counts. Home's Familiar Artists. */
export const topArtists = (limit: number) => invoke<TopArtist[]>('top_artists', { limit });
/** "Your year in Aura" and "Your month" (Rust `wrapped.rs`). Times in seconds. */
export interface Recap {
	secs: number;
	plays: number;
	songs: number;
	artists: number;
	/** As in `ListeningStats`. */
	days: [string, number][];
	hours: number[];
	/** Most played first, fifty at most. */
	topSongs: TopSong[];
	topArtists: TopArtist[];
	topAlbums: TopAlbum[];
	/** Artists never heard before the window, and the one of them heard most. */
	newArtists: number;
	topNewArtist: TopArtist | null;
	firstSong: [SongItem, number] | null;
	/** From files on this computer, from the user's clouds, from YouTube Music. */
	sources: [number, number, number];
	/** Seconds and plays of the stretch it is compared with. */
	before: [number, number];
	firstAt: number | null;
}
export const wrapped = (since: number, until: number, before: [number, number]) =>
	invoke<Recap>('wrapped', { since, until, before });
/** The artists played most in the last four weeks, for Home's two personal sections. */
export const homeTaste = () => invoke<TasteArtist[]>('home_taste');
/** A Moods & Genres category, shelf by shelf (`getBrowseGrid` flattens them). */
export const getMoodShelves = (params: string) =>
	invoke<HomeSection[]>('get_mood_shelves', { params });
/** One of the shelves Aura makes for Home by itself. `smarthome.ts` has their titles. */
export type SmartShelf = {
	id: string;
	/** The part of its title that changes: a year, a style, a season, what it is similar to. */
	name?: string;
	label?: { style: string | null; praise: boolean; calm: boolean };
	items: BrowseItem[];
};
export type SmartGroup = 'local' | 'mixes' | 'similar' | 'seasonal' | 'weekly' | 'daily';
export const homeShelves = (group: SmartGroup, spanish: boolean, country?: string) =>
	invoke<SmartShelf[]>('home_shelves', { group, spanish, country });
/** Song cards in the listener's order; what was shown for days and never played goes last. */
export const homeRanked = (items: BrowseItem[]) => invoke<BrowseItem[]>('home_ranked', { items });
export const homeShown = (ids: string[]) => invoke<void>('home_shown', { ids });
export const homeTapped = (id: string) => invoke<void>('home_tapped', { id });
/** Fifty of the listener's own songs, others each time. */
export const tasteMix = (current?: string) => invoke<SongItem[]>('taste_mix', { current });
/** What the search learns from: a search made, something opened from one, one taken out or all. */
export const searchMade = (query: string) => invoke<void>('search_made', { query });
export const searchOpened = (item: BrowseItem) => invoke<void>('search_opened', { item });
export const searchForgotten = (query?: string) => invoke<void>('search_forgotten', { query });
export const searchSeed = (searches: [string, number][]) =>
	invoke<void>('search_seed', { searches });
/** The songs of an artist's radio, not played. */
export const artistRadio = (artistId: string) =>
	invoke<SongItem[]>('artist_radio', { artistId });
/** An artist's radio without them and without anything already heard, shuffled. */
export const discoveryStation = (artistId: string) =>
	invoke<SongItem[]>('discovery_station', { artistId });
/** Forget every counted play. On Repeat empties with it. */
export const clearListeningHistory = () => invoke<void>('clear_listening_history');
/**
 * `start`: the clicked track index, or `null` for "just play it" (random opener under shuffle).
 * `sourceId`: the page's playlist/album playlist id — makes autoplay continue with that
 * context's radio (omit to fall back to song radio seeded from the queue's last track).
 * `sourceName`: the page title, for the queue panel's "Next from" header.
 * `shuffle`: turn shuffle on for this queue — pass items in their real order, Rust shuffles.
 */
export const playPlaylist = (
	items: SongItem[],
	start: number | null,
	sourceId?: string,
	sourceName?: string,
	shuffle?: boolean,
	continuation?: string
) => invoke<void>('play_playlist', { items, start, sourceId, sourceName, shuffle, continuation });
/**
 * Start a radio: an endless YouTube-generated queue seeded on this item. `id` is the videoId
 * (song) or browseId/playlistId (everything else) — Rust resolves it to a radio playlist, so the
 * UI never builds one. `name` titles the queue ("<name> Radio").
 *
 * A song radio on the track that's already playing splices in behind it (no re-buffer); every
 * other case replaces the queue. Rejects when YouTube has no radio for the item.
 */
/** `start` (seconds) only applies to a song radio: the seed song opens at that offset. */
export const startRadio = (
	kind: 'song' | 'artist' | 'album' | 'playlist',
	id: string,
	name?: string,
	start?: number
) => invoke<void>('start_radio', { kind, id, name, start });
// --- downloads (downloads.rs) ---------------------------------------------------------------
/** Kept inside Aura to play with no connection, or written to the user's folder. */
export type DownloadKind = 'offline' | 'mp3' | 'video';
export interface DownloadTarget {
	videoId: string;
	kind: DownloadKind;
}
export interface Download extends DownloadTarget {
	status: 'queued' | 'running' | 'done' | 'failed';
	song: SongItem;
	path?: string | null;
	bytes: number;
	/** The owner's, lent to a guest: it plays, but isn't theirs to delete. */
	borrowed: boolean;
	/** Why it failed, as a code: `failureReason` words it. */
	error?: string | null;
	addedAt: number;
	progress: number;
}
/** The album or playlist songs are asked for with. */
export interface DownloadedList {
	id: string;
	title: string;
	thumbnail?: string;
}
export const downloadsList = () => invoke<Download[]>('downloads_list');
/**
 * `withVideo` keeps a music video's picture with its offline copy. `list` is the album or playlist
 * the songs were asked for with: its MP3s go in a folder of its own.
 */
export const downloadsAdd = (
	songs: SongItem[],
	kind: DownloadKind,
	withVideo: boolean,
	list?: DownloadedList
) => invoke<{ added: number; already: number }>('downloads_add', { songs, kind, withVideo, list });
/** Cancels what is under way and deletes what is done, exported files included. */
export const downloadsRemove = (targets: DownloadTarget[]) =>
	invoke<void>('downloads_remove', { targets });
export const downloadsRetry = (targets: DownloadTarget[]) =>
	invoke<void>('downloads_retry', {
		targets: targets.map(({ videoId, kind }) => ({ videoId, kind }))
	});
export const downloadFolder = () => invoke<string>('download_folder');
export const openDownloadFolder = () => invoke<void>('open_download_folder');
export const openDownload = (videoId: string, kind: DownloadKind, inFolder: boolean) =>
	invoke<void>('open_download', { videoId, kind, inFolder });
/** A like downloads the song (when the setting is on); taking it back in time stops that. */
export const downloadLiked = (song: SongItem, liked: boolean) =>
	invoke<void>('download_liked', { song, liked });
export const autoDownloadPlaylists = () => invoke<string[]>('auto_download_playlists');
export const setAutoDownloadPlaylist = (id: string, on: boolean) =>
	invoke<void>('set_auto_download_playlist', { id, on });

export const getAlbum = (id: string) => invoke<AlbumPage>('get_album', { id }).then(wordedPage);
/** A `LOCALALBUM:` or `LOCALARTIST:` page once the web was asked about it (Rust `local_web.rs`). */
export const completeLocal = (id: string) =>
	invoke<AlbumPage>('complete_local', { id }).then(wordedPage);
/** Where the names on one of the user's own songs lead: local pages, which go on to streaming. */
export type OwnLinks = { artistRuns: ArtistRun[]; albumId: string | null };
export const ownLinks = (id: string) => invoke<OwnLinks>('own_links', { id });
/** The song a file is on YouTube Music; null when that isn't certain. */
export const localSongOnWeb = (id: string) =>
	invoke<SongItem | null>('local_song_on_web', { id });
/** By the name asked for. Absent: not known yet. Empty: iTunes has none. */
export const artistGenres = (names: string[]) =>
	invoke<Record<string, string>>('artist_genres', { names });
/** By album id. Absent: its page didn't load. Empty: it says none, or is a compilation. */
export const albumYears = (albums: { id: string; title?: string }[]) =>
	invoke<Record<string, string>>('album_years', { albums });
/** What iTunes says about this very album. `released` is `YYYY-MM-DD`. */
export const albumFacts = (artist: string, title: string, year?: string) =>
	invoke<{ genre: string | null; released: string | null }>('album_facts', { artist, title, year });
export const getArtist = (id: string) => invoke<ArtistPage>('get_artist', { id });
/** Other artists' releases this one is featured on (#456). `songsId` is the page's `topSongsId`. */
/** What the artist's own list of songs adds to their page: all the popular ones, and "Appears on". */
export const getArtistAppearsOn = (id: string, songsId: string) =>
	invoke<{ appearsOn: BrowseItem[]; songs: SongItem[] }>('get_artist_appears_on', { id, songsId });
/** The user's liked songs of an artist, the most played first. */
export const artistLikedSongs = (id: string, name: string) =>
	invoke<SongItem[]>('artist_liked_songs', { id, name });
/** An artist page completed with what the other stores list (Rust `discography.rs`). */
export interface Discography {
	/** The popular songs in the order they are really played, in place of the page's. */
	topSongs?: SongItem[];
	/** The release to pin above the rest, its year as subtitle. */
	latest: BrowseItem | null;
	/** Apple Music's essential albums that the page has, with its line about each. */
	essentials: { item: BrowseItem; note: string | null }[];
	/** The page's shelves, in place of its own. */
	sections: ArtistPage['sections'];
	/** Where among `sections` the user's own songs of the artist go. */
	library: number;
	/** Where among `sections` the "Appears on" shelf goes. */
	tail: number;
	/** Who the artist is, when YouTube Music doesn't say. */
	bio: ArtistBio | null;
	/** Every source was asked for it. */
	bioSettled: boolean;
	spotifyListeners?: number;
	/** What `animatedArtist` takes. */
	appleArtist?: string;
	/** Guest records to add after the ones "Appears on" already shows. */
	appearsOn: BrowseItem[];
	/** There are guest records left, for `completeGuests`. */
	moreGuests: boolean;
}

/** What another source says of an artist. */
export interface ArtistBio {
	text: string;
	source: 'wikipedia' | 'apple' | 'spotify';
	language: string | null;
}
/** Who the artist is, when YouTube Music doesn't say. */
export const artistBio = (id: string) =>
	invoke<ArtistBio | null>('artist_bio', { id, region: region(), language: currentLocale.id });
/** `text` in the app's language; null when it already is in it. `from` is its own, if known. */
export const translateAbout = (text: string, language: string, from?: string | null) =>
	invoke<{ text: string; from: string } | null>('translate_about', { text, language, from });

/** The user's country, which picks the store whose catalogue is read ("es-HN" is "HN"). */
const region = () => {
	for (const l of navigator.languages) {
		const r = new Intl.Locale(l).region;
		if (r) return r;
	}
	return '';
};

/** A completion under way: `done` settles when it ends, and `stop` ends it early. */
export interface Completion {
	done: Promise<void>;
	stop: () => void;
}

let runs = 0;
function completing<T>(command: string, args: object, onfound: (found: T) => void): Completion {
	const run = `${Date.now()}-${++runs}`;
	let on = true;
	const found = new Channel<T>();
	found.onmessage = (m) => {
		if (on) onfound(m);
	};
	const done = invoke<void>(command, {
		...args,
		run,
		region: region(),
		language: currentLocale.id,
		found
	});
	return {
		done,
		stop: () => {
			on = false;
			invoke<void>('stop_completing', { run }).catch(() => {});
		}
	};
}

/** Complete an artist page. `guests` is the "Appears on" shelf it already shows. */
export const completeArtist = (
	id: string,
	guests: BrowseItem[],
	labels: Record<
		'albums' | 'singles' | 'live' | 'compilations' | 'playlists' | 'videos' | 'similar',
		string
	>,
	onfound: (found: Discography) => void
) => completing('complete_artist', { id, guests, labels }, onfound);
/** Look for the guest records `completeArtist` left. Each batch is of new ones only. */
export const completeGuests = (id: string, onfound: (found: BrowseItem[]) => void) =>
	completing('complete_guests', { id }, onfound);
/** Complete the list an artist's shelf called `title` opens. Each answer is the whole list. */
export const completeList = (
	id: string,
	title: string,
	base: BrowseItem[],
	onfound: (found: BrowseItem[]) => void
) => completing('complete_list', { id, title, base }, onfound);
/** Find the first songs of the stores' lists `ids`, so they open at once. */
export const prepareLists = (ids: string[]) =>
	completing('prepare_lists', { ids }, () => {});
/** The artist's songs that a search finds and `listed`, their own list, leaves out. */
export const missingSongs = (id: string, listed: SongItem[]) =>
	invoke<SongItem[]>('missing_songs', {
		id,
		listed: listed.map((s) => ({
			id: s.video_id,
			title: s.title,
			by: s.artist_runs?.[0]?.text ?? s.artists
		}))
	});
/** A Moods & Genres tile. `params` opens its page (`getMoodShelves`). */
export interface Mood {
	title: string;
	params: string;
	/** YouTube's own colour for the tile, `#rrggbb`. */
	color: string;
}
export interface MoodSection {
	title: string;
	items: Mood[];
}
export const getMoods = () => invoke<MoodSection[]>('get_moods');
/** A cover per tile (the first playlist in its category), keyed by the tile's `params`. */
export const getMoodArt = (params: string[]) =>
	invoke<Record<string, string>>('get_mood_art', { params });
export const getBrowseGrid = (id: string, params?: string) =>
	invoke<BrowseItem[]>('get_browse_grid', { id, params });

// --- the user's own music (Rust own.rs, local_scan.rs) --------------------------------------------
// A collection can be hundreds of thousands of songs, so no list of them ever comes whole: a question
// (`OwnAsk`) is answered with how many there are and a token, and the rows are asked for as they are
// about to be drawn (`own.svelte.ts`).

export type OwnSource = 'local' | 'cloud';
export type OwnView = 'songs' | 'albums' | 'artists' | 'genres' | 'years' | 'folders' | 'playlists';
export type OwnSort =
	| 'name'
	| 'artist'
	| 'album'
	| 'year'
	| 'quality'
	| 'duration'
	| 'size'
	| 'added'
	| 'songs'
	/** The most listened to, and what was listened to last. */
	| 'plays'
	| 'heard';
/** What the user did with a song: liked it, listened to it, keeps it for offline (cloud only). */
export type OwnMark = 'liked' | 'played' | 'kept';
export type OwnKind = 'album' | 'ep' | 'single';
export interface OwnAsk {
	source: OwnSource;
	view: OwnView;
	query?: string;
	/** By the ids of the cards. */
	genre?: string;
	year?: number;
	/** With all that is inside; for the `folders` view, the one that is open. */
	folder?: string;
	artist?: string;
	album?: string;
	hires?: boolean;
	lossless?: boolean;
	mark?: OwnMark;
	kind?: OwnKind;
	/** Those of a list that fills itself. */
	rules?: AutoRule[];
	sort?: OwnSort;
	desc?: boolean;
}
export interface OwnFound {
	token: number;
	total: number;
	secs: number;
	size: number;
	/** Where each letter starts, when the list goes by a name. */
	letters: [string, number][];
}
export interface OwnSong {
	song: SongItem;
	year: number;
	genre: string;
	/** "FLAC 24/96", "MP3 320". */
	quality: string;
	hires: boolean;
	size: number;
	/** Its path or cloud id. The song's own id can be the one it has on YouTube Music. */
	file: string;
	/** A cloud song on this computer too, or on its way (`false`). */
	kept: boolean | null;
}
export interface OwnCard {
	item: BrowseItem;
	songs: number;
	size: number;
	year: number;
	hires: boolean;
	/** Covers for one with no picture of its own. */
	faces: string[];
}
/** `gone`: deleted since the list was made. */
export type OwnLine = { song: OwnSong } | { card: OwnCard } | 'gone';
export interface OwnOverview {
	songs: number;
	albums: number;
	eps: number;
	singles: number;
	artists: number;
	genres: number;
	folders: number;
	playlists: number;
	hires: number;
	years: [number, number] | null;
	size: number;
	secs: number;
	/** The artists there is most of. */
	leads: { name: string; channel: string | null; picture: string | null }[];
	/** The newest albums'. */
	covers: string[];
	/** The folders added, or the clouds (`aura-onedrive`). */
	roots: { path: string; songs: number; size: number }[];
	faces: Partial<Record<OwnView | 'hires', string[]>>;
}
/** What `ownRows` and `ownPlay` reject with when the list is not kept any more: ask again. */
export const OWN_STALE = 'stale';
export const ownFind = (ask: OwnAsk) => invoke<OwnFound>('own_find', { ask });
export const ownRows = (token: number, offset: number, limit: number) =>
	invoke<OwnLine[]>('own_rows', { token, offset, limit }).then((rows) =>
		rows.map((r) =>
			typeof r === 'object' && 'card' in r ? { card: { ...r.card, item: wordedCard(r.card.item) } } : r
		)
	);
export const ownPlay = (token: number, index: number | null, shuffle: boolean, name?: string) =>
	invoke<void>('own_play', { token, index, shuffle, name });
/** What a song has to be to be in a list that fills itself (`own/rules.rs`). Two of a kind are either
 *  of them, different kinds are all of them. */
export type AutoRule =
	| { by: 'genre' | 'artist'; id: string; name: string }
	/** "hires", "lossless", or a format: "FLAC". */
	| { by: 'sound'; is: string }
	| { by: 'years'; from: number; to: number }
	| { by: 'added'; days: number }
	| { by: 'done'; what: AutoDone };
export type AutoDone = 'liked' | 'often' | 'never' | 'lately' | 'forgotten';
export interface AutoList {
	id: string;
	source: OwnSource;
	title: string;
	rules: AutoRule[];
}
export interface AutoCard extends AutoList {
	songs: number;
	faces: string[];
}
export const ownAutoLists = (source: OwnSource) => invoke<AutoCard[]>('own_auto_lists', { source });
export const ownAutoList = (id: string) => invoke<AutoList | null>('own_auto_list', { id });
/** Make one, with no id, or change the one that has it. Answers its id. */
export const ownAutoSave = (list: AutoList) => invoke<string>('own_auto_save', { list });
export const ownAutoDelete = (id: string) => invoke<void>('own_auto_delete', { id });
export const onOwnAutoLists = (cb: () => void): Promise<UnlistenFn> =>
	listen('own-auto-lists', () => cb());
/** The main window as the small one the video floats in, or itself again. */
export const floatWindow = (on: boolean) => invoke<void>('float_window', { on });
export const ownFormats = (source: OwnSource) => invoke<string[]>('own_formats', { source });

/** One file of a song there are several of; the best one comes first. */
export interface OwnCopy extends OwnSong {
	folder: string;
}
export const ownTwice = (source: OwnSource) =>
	invoke<{ token: number; songs: number; extra: number }>('own_twice', { source });
export const ownTwiceRows = (token: number, from: number, to: number) =>
	invoke<OwnCopy[][]>('own_twice_rows', { token, from, to });
/** Open the folder of a file of this computer. */
export const ownShowFile = (file: string) => invoke<void>('own_show_file', { file });
export const ownOverview = (source: OwnSource) => invoke<OwnOverview>('own_overview', { source });
/** The file of the user's own a song plays from, if it does. `kept` as in `OwnSong`. */
export const ownFile = (id: string) =>
	invoke<{ file: string; cloud: boolean; kept: boolean | null } | null>('own_file', { id });
/** Some songs of the user's own by their files, or all of a list. */
export type OwnWhich = { files: string[] } | { ask: OwnAsk };
/** Bring cloud songs to this computer, for when there is no connection. Answers how many they are. */
export const ownKeep = (which: OwnWhich) => invoke<number>('own_keep', { which });
export const ownLetGo = (which: OwnWhich) => invoke<void>('own_let_go', { which });
export interface OwnKept {
	songs: number;
	size: number;
	waiting: number;
	/** Of the one on its way. */
	percent: number | null;
	failed: string | null;
}
export const ownKept = () => invoke<OwnKept>('own_kept');
export const onOwnKept = (cb: (k: OwnKept) => void): Promise<UnlistenFn> =>
	listen<OwnKept>('cloud-kept', (e) => cb(e.payload));
/** The first thousand songs of a list, for the queue. */
export const ownSongs = (ask: OwnAsk) => invoke<SongItem[]>('own_songs', { ask });
/** Save the file of a song wherever the user picks; `false` when they pick nothing. */
/** What a file says of itself, as text; '' is nothing. */
export interface OwnDetails {
	title: string;
	artist: string;
	albumArtist: string;
	album: string;
	year: string;
	genre: string;
	track: string;
	disc: string;
}
export interface OwnSheet {
	details: OwnDetails;
	cover: string | null;
	/** The songs that share its cover, itself included. */
	onAlbum: number;
}
export const ownDetails = (file: string) => invoke<OwnSheet>('own_details', { file });
/** Let the page draw a picture of this computer. */
export const ownPicture = (path: string) => invoke<void>('own_picture', { path });
export const ownCorrect = (file: string, details: OwnDetails, cover: string | null) =>
	invoke<void>('own_correct', { file, details, cover });
export const ownSaveCopy = (file: string) => invoke<boolean>('own_save_copy', { file });
/** A song of their own was liked, or not any more. */
export const onOwnMarks = (cb: () => void): Promise<UnlistenFn> => listen('own-marks', () => cb());
/** Files that were moved: the old and the new id of each song. */
export const onOwnMoved = (cb: (moved: Record<string, string>) => void): Promise<UnlistenFn> =>
	listen<Record<string, string>>('own-moved', (e) => cb(e.payload));

/** How the artists in one tag come apart. */
export interface ArtistSplit {
	separators: { key: string; label: string; on: boolean }[];
	/** The user's own names that are one act, and the ones that come with Aura. */
	names: string[];
	included: string[];
}
export const artistSplit = () => invoke<ArtistSplit>('artist_split');
export const setArtistSplit = (choice: { separators: string[]; names: string[] }) =>
	invoke<ArtistSplit>('set_artist_split', { choice });

/** Of these ids, the ones of files, albums and artists that are gone. */
export const ownMissing = (ids: string[]) => invoke<string[]>('own_missing', { ids });
/** A collection is not what it was. */
export const onOwnChanged = (cb: (source: OwnSource) => void): Promise<UnlistenFn> =>
	listen<{ source: OwnSource }>('own-changed', (e) => cb(e.payload.source));

export interface OwnProgress {
	found: number;
	read: number;
	/** 0 while the folders are still being listed. */
	toRead: number;
}
export interface LocalStatus {
	folders: {
		path: string;
		/** False with its drive unplugged. */
		online: boolean;
		songs: number;
		size: number;
	}[];
	/** Folders inside those that are left out, and the seconds a song has to last to be in. */
	excluded: string[];
	shortest: number;
	progress: OwnProgress | null;
}
export const localStatus = () => invoke<LocalStatus>('local_status');
/** Read the folders again: at once if `asked` for by the user, else only when it has been a while. */
export const localScan = (asked: boolean) => invoke<void>('local_scan', { asked });
export const localAddFolder = (path: string) => invoke<LocalStatus>('local_add_folder', { path });
export const localRemoveFolder = (path: string) =>
	invoke<LocalStatus>('local_remove_folder', { path });
export const localExclude = (path: string, out: boolean) =>
	invoke<LocalStatus>('local_exclude', { path, out });
export const localSetShortest = (secs: number) =>
	invoke<LocalStatus>('local_set_shortest', { secs });
/** Every file, also the ones that didn't change. */
export const localReadAgain = () => invoke<void>('local_read_again');
/** `null`: the folders are read. */
export const onOwnProgress = (cb: (p: OwnProgress | null) => void): Promise<UnlistenFn> =>
	listen<OwnProgress | null>('own-progress', (e) => cb(e.payload));
export const onOwnScanned = (cb: () => void): Promise<UnlistenFn> => listen('own-scanned', () => cb());

// --- not interested, less of this (state/likes.rs) ----------------------------------------------
export type HiddenKind = 'song' | 'artist' | 'album' | 'playlist' | 'soft_song' | 'soft_artist';
export interface HiddenName {
	title: string;
	subtitle?: string;
	thumbnail?: string;
}
export interface HiddenItem {
	kind: HiddenKind;
	id: string;
	/** Null when only the id is known. */
	title: string | null;
	subtitle: string | null;
	thumbnail: string | null;
}
/** What a «Less of this» marked, for its undo. */
export interface LessOf {
	song: string | null;
	artist: string | null;
	artistName: string | null;
}
/** Why Aura put a song in the queue. */
export interface QueueReason {
	kind: 'chain_song' | 'chain_artist' | 'hour_artist' | 'liked_artist' | 'discover' | 'similar';
	artist?: string;
}
export const hiddenItems = () => invoke<HiddenItem[]>('hidden_items');
export const hideItem = (kind: 'album' | 'playlist', id: string, name: HiddenName) =>
	invoke<void>('hide_item', { kind, id, name });
export const unhideItem = (kind: HiddenKind, id: string) =>
	invoke<void>('unhide_item', { kind, id });
export const lessOfSong = (song: SongItem) => invoke<LessOf>('less_of_song', { song });
export const likesOfArtist = (id: string | undefined, name: string) =>
	invoke<number>('likes_of_artist', { id, name });
/** Something done here that says the user likes a song without saying so. */
export const noteSoftLike = (videoId: string, source: 'playlist' | 'download' | 'share' | 'lyrics') =>
	invoke<void>('note_soft_like', { videoId, source }).catch(() => {});
export const queueReasons = () => invoke<Record<string, QueueReason>>('queue_reasons');

/** What the listener says about the style the queue follows. */
export type StyleSaid = { kind: 'exact'; style: string } | { kind: 'similar' } | { kind: 'any_style' };
export type QueueMoment = 'exercise' | 'party' | 'focus' | 'relax';
export type QueueFocus = 'FAMILIAR' | 'BALANCED' | 'DISCOVER';
/** What the smart queue recognised, and what its last songs were held to. */
export interface QueueFollow {
	detected: string[];
	styles: string[];
	christian: boolean;
	language: string | null;
	override: StyleSaid | null;
	fence: 'style' | 'family' | 'none';
}
/** A radio the queue can be turned to. */
export interface QueueChip {
	kind: 'related' | 'artist' | 'mix';
	label: string;
	radio: string | null;
}
export interface QueueSteering {
	follow: QueueFollow | null;
	moment: QueueMoment | null;
	focus: QueueFocus;
	/** Every style there is to choose from, from A to Z. */
	styles: { id: string; name: string }[];
	chip: QueueChip;
}
/** Null when nothing is steered: no queue, or autoplay is off. */
export const queueSteering = () => invoke<QueueSteering | null>('queue_steering');
export const queueChips = () => invoke<QueueChip[]>('queue_chips');
/** `false`: that radio had nothing new, and the queue stays as it was. */
export const turnQueue = (chip: QueueChip) => invoke<boolean>('turn_queue', { chip });
/** Null goes back to the style Aura recognised. */
export const setQueueStyle = (said: StyleSaid | null) => invoke<void>('set_queue_style', { said });
/** `rebuild` makes the queue again that way, instead of only correcting what it follows. */
export const setQueueFaith = (christian: boolean, rebuild: boolean) =>
	invoke<void>('set_queue_faith', { christian, rebuild });
export const setQueueMoment = (moment: QueueMoment | null) =>
	invoke<void>('set_queue_moment', { moment });
/** The mood chip chosen on Home, which the queue follows too. Nothing given: none. */
export const setMood = (params?: string, title?: string) =>
	invoke<void>('set_mood', { params, title });
export const onQueueSteering = (cb: () => void): Promise<UnlistenFn> =>
	listen('queue-steering', () => cb());

export const onHiddenChanged = (cb: () => void): Promise<UnlistenFn> =>
	listen('hidden-changed', () => cb());

/** Stops recommending the artist: out of the live queue, and their likes, saved albums and follow
 *  taken away until it is undone (`unhideItem`). */
export const blockArtist = (id: string | undefined, name: string) =>
	invoke<void>('block_artist', { id, name });

// --- write actions (context/01 ✎) ----------------------------------------------------------
/** Like, dislike, or clear the rating. YouTube's three states are mutually exclusive, so a dislike
 *  un-likes in the same call. */
export const rate = (song: SongItem, rating: Rating) => invoke<void>('rate', { song, rating });
/** What `addToPlaylist` rejects with when the playlist belongs to someone else. */
export const PLAYLIST_NOT_EDITABLE = 'not_editable';
/** `false` = the playlist already had this track, so YouTube added nothing. */
export const addToPlaylist = (playlistId: string, videoId: string, allowDuplicates = false) =>
	invoke<boolean>('add_to_playlist', { playlistId, videoId, allowDuplicates });
export const removeFromPlaylist = (playlistId: string, videoId: string, setVideoId: string) =>
	invoke<void>('remove_from_playlist', { playlistId, videoId, setVideoId });

/** Bulk removal: one request, all or nothing. `tracks` is [videoId, setVideoId] per row. */
export const removeManyFromPlaylist = (playlistId: string, tracks: [string, string][]) =>
	invoke<void>('remove_many_from_playlist', { playlistId, tracks });
/** Move a playlist row in front of another one (`beforeSetVideoId`), or to the end when null. */
export const moveInPlaylist = (playlistId: string, setVideoId: string, beforeSetVideoId: string | null) =>
	invoke<void>('move_in_playlist', { playlistId, setVideoId, beforeSetVideoId });
/** `local` keeps it on this machine instead of the account, the only kind there is signed out.
 *  Answers the new id: a `LOCALPLAYLIST:` browseId for a local one, YouTube's playlist id else. */
export const createPlaylist = (title: string, local = false) =>
	invoke<string>('create_playlist', { title, local });
/** Open a playlist you own to collaborators, or close it. Opening answers a fresh invite link.
 *  `makeUnlisted`: it is private, which takes no collaborators, so it goes unlisted first. */
export const setPlaylistCollaboration = (playlistId: string, enabled: boolean, makeUnlisted = false) =>
	invoke<string | null>('set_playlist_collaboration', { playlistId, enabled, makeUnlisted });
/** Another invite link for a playlist already open to collaborators. Never closes it. */
export const getPlaylistInviteLink = (playlistId: string) =>
	invoke<string>('playlist_invite_link', { playlistId });
/** Join a collaborative playlist with the `jct` token from its invite link. `false`: YouTube
 *  refused it the way it refuses a collaborator already in, which only the library can confirm. */
export const joinPlaylistCollaboration = (playlistId: string, token: string) =>
	invoke<boolean>('join_playlist_collaboration', { playlistId, token });
/** What the collaboration commands reject with, codes the UI words: YouTube wouldn't open the
 *  playlist; it wouldn't and the playlist was left unlisted; the invite link no longer works. */
export const COLLAB_REFUSED = 'collab_refused';
export const COLLAB_LEFT_UNLISTED = 'collab_left_unlisted';
export const INVITE_INVALID = 'invite_invalid';
/** Add whole songs to a playlist on this machine, in one write. Answers per song whether it went
 *  in: `false` means the playlist already had it. Local files are fine here. */
export const addToLocalPlaylist = (playlistId: string, items: SongItem[]) =>
	invoke<boolean[]>('add_to_local_playlist', { playlistId, items });
/** Name / description / visibility, from the "Edit playlist" dialog. Leave a field out and
 *  YouTube is never told about it, so an untouched one can't be overwritten. */
export const editPlaylistDetails = (
	playlistId: string,
	changes: { name?: string; description?: string; privacy?: 'PUBLIC' | 'UNLISTED' | 'PRIVATE' }
) => invoke<void>('edit_playlist_details', { playlistId, ...changes });
/** Custom playlist artwork. `path` is a file the user picked; `null` drops it. Answers where the
 *  local copy went, and on a removal the thumbnail YouTube rebuilt from the tracks (that one is
 *  worth waiting for: YouTube's own thumbnail is the cover being removed until it lands). */
export const setPlaylistCover = (playlistId: string, path: string | null) =>
	invoke<{ cover?: string; thumbnail?: string }>('set_playlist_cover', { playlistId, path });
export const deletePlaylist = (playlistId: string) =>
	invoke<void>('delete_playlist', { playlistId });
export const subscribe = (channelId: string, subscribed: boolean, name?: string, cover?: string) =>
	invoke<void>('subscribe', { channelId, subscribed, name, cover });
/** The names of the artists the user is subscribed to, as this computer last knew them. */
export const followedNames = () => invoke<string[]>('followed_names');
/** The account's subscriptions were just read. */
export const onFollowsRead = (cb: () => void): Promise<UnlistenFn> =>
	listen('follows-read', () => cb());
/** An artist followed, or no longer followed, on another of the user's devices. */
export const onFollowed = (
	cb: (artist: { channelId: string; name: string; on: boolean }) => void
): Promise<UnlistenFn> =>
	listen<{ channelId: string; name: string; on: boolean }>('followed', (e) => cb(e.payload));
/** The same for an album. */
export const onAlbumSaved = (
	cb: (album: { id: string; title: string; cover: string; on: boolean }) => void
): Promise<UnlistenFn> =>
	listen<{ id: string; title: string; cover: string; on: boolean }>('album-saved', (e) =>
		cb(e.payload)
	);
/** Add a song to Library ▸ Songs, or take it out. `token` is `SongItem.library.add_token` /
 *  `.remove_token`; YouTube mints them per row, so they come from the list the song was shown in. */
export const setSongSaved = (token: string) => invoke<void>('set_song_saved', { token });
/** Save an album to the library (or remove it). `playlistId` is `AlbumPage.playlistId`. `id` and
 *  `album` are its page, for the user's other devices; a playlist goes without them. */
export const setAlbumSaved = (
	playlistId: string,
	saved: boolean,
	id?: string,
	album?: AlbumPage
) =>
	invoke<void>('set_album_saved', {
		playlistId,
		saved,
		album: album && {
			id,
			title: album.title ?? '',
			cover: album.thumbnail,
			songs: album.items.length
		}
	});

// --- cloud music (Rust cloud/) -------------------------------------------------------------------
// A song in OneDrive or Dropbox is a local song (`LOCAL:aura-cloud://…`) and rides everything below
// `isLocalId`. Rejections are short codes worded by `cloudError` in cloud.svelte.ts.

export type CloudProvider = 'onedrive' | 'dropbox';
export interface CloudAccount {
	provider: CloudProvider;
	connected: boolean;
	/** The provider stopped taking the sign-in. */
	reconnect: boolean;
	/** The ones with music in them. `''` is the whole cloud. */
	folders: string[];
}
export interface CloudStatus {
	accounts: CloudAccount[];
	login: {
		provider: CloudProvider;
		/** `component`: fetching what talks to the clouds, once. */
		step: 'component' | 'starting' | 'browser';
		percent: number;
	} | null;
	/** `toRead` is 0 while the folders are still being listed. */
	indexing: { folders: number; songs: number; read: number; toRead: number } | null;
	songs: number;
	/** Songs still known by their file name alone. */
	pending: number;
	indexedAt: number | null;
}
export const cloudStatus = () => invoke<CloudStatus>('cloud_status');
/** Resolves once the user has signed in on the provider's page. `page` words the page they end on. */
export const cloudConnect = (
	provider: CloudProvider,
	page: { doneTitle: string; doneBody: string; failedTitle: string; failedBody: string }
) => invoke<CloudStatus>('cloud_connect', { provider, page });
export const cloudCancel = () => invoke<void>('cloud_cancel');
export const cloudDisconnect = (provider: CloudProvider) =>
	invoke<CloudStatus>('cloud_disconnect', { provider });
export const cloudBrowse = (provider: CloudProvider, path: string) =>
	invoke<{ name: string; path: string }[]>('cloud_browse', { provider, path });
export const cloudSetFolders = (provider: CloudProvider, folders: string[]) =>
	invoke<CloudStatus>('cloud_set_folders', { provider, folders });
export const cloudSync = () => invoke<void>('cloud_sync');
export const onCloudStatus = (cb: (s: CloudStatus) => void): Promise<UnlistenFn> =>
	listen<CloudStatus>('cloud-status', (e) => cb(e.payload));
/** A run over the clouds ended: `ok`, or the code of what stopped it. */
export const onCloudLibrary = (cb: (outcome: string) => void): Promise<UnlistenFn> =>
	listen<{ outcome: string }>('cloud-library', (e) => cb(e.payload.outcome));

/** Rust words its messages in English (it never learns the UI language); these come out in it. */
function cloudText(msg: string): string {
	switch (msg) {
		case 'Connect your cloud again in Library, Cloud.':
			return t('cloud.play_reconnect');
		case "Your cloud can't be reached. Check your connection.":
			return t('cloud.errors.offline');
		case 'This song from your cloud could not be opened.':
			return t('cloud.play_failed');
		case 'YouTube would not serve this song without an account, and guest mode has none.':
			return t('guest.needs_account');
		case "The drive this song is on isn't connected.":
			return t('own.drive_unplugged');
		case 'Offline mode is on and this song needs the internet.':
			return t('offline.needs_internet');
		case 'Offline. Skipped to a song on this computer.':
			return t('offline.skipped');
		case "Your audio device is unavailable. Press play once it's back.":
			return t('player.audio_device_lost');
		case "Windows can't open this audio device in its current format.":
			return t('player.audio_device_format');
		case 'Waiting for your audio device.':
			return t('player.audio_device_waiting');
	}
	const gone = /^(.*) is no longer in your cloud$/.exec(msg);
	return gone ? t('cloud.song_gone', { title: gone[1] }) : msg;
}

// --- backup (Rust backup.rs) ---------------------------------------------------------------------
// `web` is this window's localStorage; Rust keeps only the keys it knows.

type Web = Record<string, string>;
export interface BackupSummary {
	createdAt: number;
	appVersion: string;
	playlists: number;
	songs: number;
	listens: number;
	likes: number;
	/** What was picked for it; empty when it holds everything. */
	parts: BackupPart[];
	/** Made by Aura for Android: `parts` is what of it has a place here, and is added. */
	android: boolean;
}
export const BACKUP_PARTS = [
	'playlists',
	'likes',
	'history',
	'shuffle',
	'following',
	'taste',
	'lyrics',
	'settings'
] as const;
export type BackupPart = (typeof BACKUP_PARTS)[number];
export interface BackupChoice {
	parts: BackupPart[];
	/** Which playlists, by id. */
	playlists: number[];
}
/** What there is to pick from. */
export interface BackupContents {
	playlists: { id: number; title: string; songs: number }[];
	likes: number;
	history: number;
	/** Songs its shuffles will not repeat yet. */
	shuffle: number;
	following: number;
	lyrics: number;
}
export interface BackupStatus {
	weekly: boolean;
	/** Where they go: the folder picked, else Aura's own. */
	folder: string;
	lastAt: number | null;
	/** Where the last one was written. */
	lastFolder: string | null;
	/** How the last automatic copy went; `elsewhere`: the folder picked failed. */
	outcome: 'ok' | 'shrunk' | 'elsewhere' | 'empty' | 'write_failed' | 'database' | null;
}
/** `choice`: only that; everything with `null`. */
export const backupSave = (path: string, web: Web, choice: BackupChoice | null) =>
	invoke<BackupSummary>('backup_save', { path, web, choice });
export const backupContents = () => invoke<BackupContents>('backup_contents');
/** Start again in the library of the account that just signed in (Rust `profiles.rs`). */
export const openAccountProfile = (web: Web) => invoke<void>('open_account_profile', { web });
/** `web`: all of localStorage, set aside for when the owner comes back. `remember`: as the guest with memory. */
export const switchGuestMode = (guest: boolean, remember: boolean, web: Web) =>
	invoke<void>('switch_guest_mode', { guest, remember, web });
export const backupInspect = (path: string) => invoke<BackupSummary>('backup_inspect', { path });
/** `keys`: every entry a restore owns; the ones missing from `entries` go back to their default. */
export const backupRestore = (path: string, web: Web) =>
	invoke<{ entries: Web; keys: string[] }>('backup_restore', { path, web });
export const backupStatus = () => invoke<BackupStatus>('backup_status');
/** `folder`: null leaves the one there is. */
export const backupSetAuto = (weekly: boolean, folder: string | null) =>
	invoke<BackupStatus>('backup_set_auto', { weekly, folder });
/** The automatic copy, when one is due (or now, with `force`). */
export const backupAuto = (web: Web, force: boolean) =>
	invoke<BackupStatus>('backup_auto', { web, force });
/** The copy every update waits for; rejects when none could be written. */
export const backupBeforeUpdate = (web: Web) => invoke<void>('backup_before_update', { web });

// --- Spotify import (spotify.rs, import.rs, #375) ----------------------------------------------
// Rejections are short codes (`private`, `busy`, ...) worded by `importError` in import.svelte.ts.

export type ImportTier = 'pending' | 'matched' | 'check' | 'missing';
export type ImportPhase = 'matching' | 'review' | 'creating' | 'done' | 'failed' | 'cancelled';
/** `liked` (Liked Songs) and `albums` (every saved album) are named in the user's language here. */
export type ImportListKind = 'playlist' | 'album' | 'liked' | 'albums';

export interface ImportListPreview {
	kind: ImportListKind;
	name: string;
	owner?: string | null;
	cover?: string | null;
	count: number;
	/** Rows that aren't songs (podcast episodes), left out. */
	skipped: number;
	/** Spotify only let the first 100 tracks be read. */
	truncated: boolean;
}
export interface ImportPreview {
	lists: ImportListPreview[];
}
export interface ImportResult {
	kind: ImportListKind;
	name: string;
	/** The browse id to open: `VL…`, or `LOCALPLAYLIST:<n>` on this device. */
	id: string;
	local: boolean;
	added: number;
	missing: number;
	removed: number;
}
export interface ImportSnapshot {
	/** The job's generation: newer jobs, higher numbers. */
	gen: number;
	phase: ImportPhase;
	/** Distinct tracks across every list being imported. */
	total: number;
	done: number;
	matched: number;
	check: number;
	missing: number;
	/** `linked`: read off a link, so it can be kept up to date with Spotify. */
	lists: {
		kind: ImportListKind;
		name: string;
		count: number;
		cover?: string | null;
		linked: boolean;
	}[];
	/** The last few tracks matched, newest first. */
	recent: { title: string; artists: string; tier: ImportTier; thumbnail?: string | null }[];
	/** While creating: steps done, steps in all. */
	step: [number, number];
	/** Pausing to stay within the hourly search budget: the unix second it goes on. */
	waitingUntil?: number | null;
	message?: string | null;
	results: ImportResult[];
	/** Set when this is an "Update from Spotify" of that playlist rather than an import. */
	update?: string | null;
	/** An update the background check started, not the user. */
	auto: boolean;
}
export interface ImportRow {
	key: string;
	title: string;
	artists: string;
	album?: string | null;
	durationMs?: number | null;
	tier: ImportTier;
	pick?: SongItem | null;
	/** Empty for matched rows. */
	candidates: SongItem[];
}
export type ImportResolved =
	| { kind: 'song'; song: SongItem }
	| { kind: 'album'; id: string }
	| { kind: 'artist'; id: string }
	| { kind: 'playlist' };

export const importReadLink = (link: string) => invoke<ImportPreview>('import_read', { link });
/** Services that only show their lists to whoever is signed in to them. */
export type ImportAccount = 'tidal' | 'amazon';
/** Opens the service's own sign-in page in a private window and reads the library behind it.
 *  `store` is Amazon's country (`music.amazon.es`). Nothing of the session is kept. */
export const importSignIn = (service: ImportAccount, title: string, store?: string) =>
	invoke<ImportPreview>('import_sign_in', { service, title, store });
export const importReadPath = (path: string) => invoke<ImportPreview>('import_read', { path });
/** A dropped file: the bytes go over as the raw request body (a webview drop has no path). */
export const importReadFile = async (file: File) =>
	invoke<ImportPreview>('import_read_file', new Uint8Array(await file.arrayBuffer()), {
		headers: { 'x-file-name': encodeURIComponent(file.name) }
	});
/** `lists` are indices into the last preview. */
export const importStart = (lists: number[]) => invoke<ImportSnapshot>('import_start', { lists });
export const importStatus = () => invoke<ImportSnapshot | null>('import_status');
export const importRows = (tier: ImportTier) => invoke<ImportRow[]>('import_rows', { tier });
/** `null` leaves the track out. A song picked here is remembered for every later import. */
export const importPick = (key: string, song: SongItem | null) =>
	invoke<ImportSnapshot>('import_pick', { key, song });
export const importCreate = (options: {
	names?: Record<number, string>;
	local?: boolean;
	/** Keep the lists read off a link up to date with Spotify on their own. */
	auto?: boolean;
}) => invoke<void>('import_create', { options });
/** Stops a running import, or puts away a finished one. */
export const importCancel = () => invoke<void>('import_cancel');
/** The Spotify link a playlist was imported from, and whether it updates by itself. */
export const importSource = (playlistId: string) =>
	invoke<{ url: string; auto: boolean } | null>('import_source', { playlistId });
export const importSetAuto = (playlistId: string, on: boolean) =>
	invoke<void>('import_set_auto', { playlistId, on });
export const importUpdate = (playlistId: string) =>
	invoke<ImportSnapshot>('import_update', { playlistId });
export const importResolve = (link: string) => invoke<ImportResolved>('import_resolve', { link });

// --- events (context/11). Each returns an unlisten fn; call it on component teardown. --------
/** The song pressed while its stream is still being found (`track-opening`). */
export type OpeningTrack = Pick<
	NowPlaying,
	'videoId' | 'title' | 'artists' | 'artistRuns' | 'thumbnail'
>;
/** Fires at the press, well before `now-playing`; null when it could not be opened. */
export const onTrackOpening = (cb: (n: OpeningTrack | null) => void): Promise<UnlistenFn> =>
	listen<OpeningTrack | null>('track-opening', (e) => cb(e.payload));
export const onNowPlaying = (cb: (n: NowPlaying) => void): Promise<UnlistenFn> =>
	listen<NowPlaying>('now-playing', (e) => cb(e.payload));
/** A larger cover of a song turned up (Rust `covers.rs`). */
export const onCoverFound = (
	cb: (videoId: string, thumbnail: string) => void
): Promise<UnlistenFn> =>
	listen<{ videoId: string; thumbnail: string }>('cover-found', (e) =>
		cb(e.payload.videoId, e.payload.thumbnail)
	);
/** A better picture than the video's frame a song's card came with, or null when there is none. */
export const songCover = (song: SongItem) => invoke<string | null>('song_cover', { song });
/** The playing song's cover came out small: look for a larger one. */
export const coverIsSmall = (videoId: string) => invoke<void>('cover_is_small', { videoId });
/**
 * The backend asked YouTube what a track's rating really is and got a different answer than the
 * row we were handed (issue #93). Fires only on a change, at most once per track start.
 */
export const onRating = (cb: (videoId: string, rating: Rating) => void): Promise<UnlistenFn> =>
	listen<{ videoId: string; rating: Rating }>('rating', (e) =>
		cb(e.payload.videoId, e.payload.rating)
	);
/** Linux and Windows: mpv has this track's music video (or will as soon as the track starts). */
export const onVideoReady = (cb: (videoId: string) => void): Promise<UnlistenFn> =>
	listen<string>('video-ready', (e) => cb(e.payload));
/** Linux and Windows: mpv has this track's music video open, in this quality. */
export const onVideoQuality = (cb: (videoId: string, height: number) => void): Promise<UnlistenFn> =>
	listen<{ videoId: string; height: number }>('video-quality', (e) =>
		cb(e.payload.videoId, e.payload.height)
	);
export const onQueueChanged = (cb: (q: QueueState) => void): Promise<UnlistenFn> =>
	listen<QueueState>('queue-changed', (e) => cb(e.payload));
/**
 * The queue moved but its track list did not: only the play pointer and the flags changed.
 * Emitted instead of `queue-changed` on every advance and skip, because the full item list is
 * megabytes on a big playlist and a Tauri event delivers its payload as JavaScript *source*.
 * `current` carries the playing row so a metadata backfill (duration, artists) still lands.
 */
export interface QueueIndex {
	currentIndex: number;
	shuffle?: boolean;
	repeat?: RepeatMode;
	sourceName?: string | null;
	sourceId?: string | null;
	prevTrack?: string | null;
	current: SongItem | null;
	autoplay?: boolean | null;
}

export const onQueueIndex = (cb: (q: QueueIndex) => void): Promise<UnlistenFn> =>
	listen<QueueIndex>('queue-index', (e) => cb(e.payload));
/**
 * Autoplay topped the queue up at the tail. Carries only the new rows plus the resulting length, so
 * an endless radio session does not re-ship the whole list (which a Tauri event delivers as
 * JavaScript *source*) every twenty tracks. `len` is the resync guard: if the array we hold does
 * not reach that length once the rows are appended, an event was missed and the panel refetches.
 */
export interface QueueAppended {
	items: SongItem[];
	len: number;
	currentIndex: number;
}

export const onQueueAppended = (cb: (q: QueueAppended) => void): Promise<UnlistenFn> =>
	listen<QueueAppended>('queue-appended', (e) => cb(e.payload));
/** Main window shown/hidden (close-to-tray, the mini player). WebKitGTK never tells the page. */
export const onUiVisible = (cb: (v: boolean) => void): Promise<UnlistenFn> =>
	listen<boolean>('ui-visible', (e) => cb(e.payload));
/** ✕ on the window, with nothing chosen for good: the page puts the question (closing.rs). */
export const onCloseAsked = (cb: () => void): Promise<UnlistenFn> => listen('close-asked', cb);
export const onStillListening = (cb: (asking: boolean) => void): Promise<UnlistenFn> =>
	listen<boolean>('still-listening', (e) => cb(e.payload));
export const stillListeningAsking = () => invoke<boolean>('still_listening_asking');
export const answerStillListening = (yes: boolean) =>
	invoke<void>('answer_still_listening', { yes });
export type RescueStep = 'connection' | 'live_fix' | 'decoder' | 'session' | 'links' | 'test_song';
export type RescueStepState = 'running' | 'done' | 'failed';
export type RescueOutcome =
	| 'fixed'
	| 'no_internet'
	| 'offline_mode_on'
	| 'session_expired'
	| 'wait_for_fix';
export const onRescueStep = (
	cb: (s: { step: RescueStep; state: RescueStepState }) => void
): Promise<UnlistenFn> =>
	listen<{ step: RescueStep; state: RescueStepState }>('rescue-step', (e) => cb(e.payload));
/** Repair playback. Rejects with the seconds left to wait when the last run was too close. */
export const rescuePlayback = () =>
	invoke<{ outcome: RescueOutcome; proxy: boolean }>('rescue_playback');
export interface ServiceStatus {
	id: 'catalog' | 'covers' | 'aura';
	/** How long it took to answer; null when it did not. */
	ms: number | null;
}
export const serviceStatus = () => invoke<ServiceStatus[]>('service_status');
/** Whether YouTube Music answers at all. */
export const networkReachable = () => invoke<boolean>('network_reachable');
/** Ask where to save a playlist and write it as CSV. Null when the window was closed. */
export const exportPlaylistCsv = (id: string, title: string) =>
	invoke<number | null>('export_playlist_csv', { id, title });
export const closeQuestionShown = () => invoke<void>('close_question_shown');
export const answerClose = (quit: boolean, remember: boolean) =>
	invoke<void>('answer_close', { quit, remember });
/** `aura-app <link>` (#348): the arguments a cold launch was given, handed over once... */
export const takeLaunchArgs = () => invoke<string[]>('take_launch_args');
/** Play the music files among launch arguments. False when there are none. */
export const openFiles = (args: string[]) => invoke<boolean>('open_files', { args });
/**
 * A window whose web process crashed or stopped responding was reloaded at Home (#807). Handed
 * over once: the main window shows it. Always null off Linux.
 */
export type WebRecovery = { reason: 'crashed' | 'unresponsive'; window: string };
export const takeWebRecovery = () => invoke<WebRecovery | null>('take_web_recovery');
/** A recovery happened while this window lived (the mini player's): take it. */
export const onWebRecovered = (cb: () => void): Promise<UnlistenFn> =>
	listen('web-recovered', () => cb());
/** ...and those of a second launch while this one runs. */
export const onOpenLink = (cb: (args: string[]) => void): Promise<UnlistenFn> =>
	listen<string[]>('open-link', (e) => cb(e.payload));
export const onPosition = (cb: (p: number) => void): Promise<UnlistenFn> =>
	listen<{ position: number }>('position', (e) => cb(e.payload.position));
export const onDuration = (cb: (d: number) => void): Promise<UnlistenFn> =>
	listen<{ duration: number }>('duration', (e) => cb(e.payload.duration));
/** Echo of every `set_volume`, so a second window's slider can't drift from what you hear. */
export const onVolume = (cb: (v: number) => void): Promise<UnlistenFn> =>
	listen<number>('volume', (e) => cb(e.payload));
export const onKaraoke = (cb: (v: boolean) => void): Promise<UnlistenFn> =>
	listen<boolean>('karaoke', (e) => cb(e.payload));
export const onKaraokeStatus = (cb: (s: KaraokeStatusEvent) => void): Promise<UnlistenFn> =>
	listen<KaraokeStatusEvent>('karaoke-status', (e) => cb(e.payload));
export const onKaraokeQueue = (cb: (e: KaraokeQueueEvent) => void): Promise<UnlistenFn> =>
	listen<KaraokeQueueEvent>('karaoke-queue', (e) => cb(e.payload));
/** The track's instrumental is (or stopped being) what plays, while the rest is still made. */
export const onKaraokeStreaming = (
	cb: (e: { videoId: string; on: boolean }) => void
): Promise<UnlistenFn> =>
	listen<{ videoId: string; on: boolean }>('karaoke-streaming', (e) => cb(e.payload));
export const onKaraokeModel = (cb: (m: KaraokeModelEvent) => void): Promise<UnlistenFn> =>
	listen<KaraokeModelEvent>('karaoke-model', (e) => cb(e.payload));
export const onPlaybackState = (cb: (s: 'playing' | 'paused') => void): Promise<UnlistenFn> =>
	listen<'playing' | 'paused'>('playback-state', (e) => cb(e.payload));
export const onPlaybackError = (cb: (msg: string) => void): Promise<UnlistenFn> =>
	listen<{ message: string }>('playback-error', (e) => cb(cloudText(e.payload.message)));
export const onPlaybackNotice = (cb: (msg: string) => void): Promise<UnlistenFn> =>
	listen<{ message: string }>('playback-notice', (e) => cb(cloudText(e.payload.message)));
/** Custom playlist artwork applied here but refused by YouTube Music (it syncs in the background,
 *  so the failure lands long after the picker closed). */
export const onCoverError = (cb: (msg: string) => void): Promise<UnlistenFn> =>
	listen<{ message: string }>('cover-error', (e) => cb(e.payload.message));
export const onImportProgress = (cb: (s: ImportSnapshot) => void): Promise<UnlistenFn> =>
	listen<ImportSnapshot>('import-progress', (e) => cb(e.payload));
/** How far a long read has got, in lists. */
export const onImportReading = (
	cb: (p: { done: number; total: number }) => void
): Promise<UnlistenFn> =>
	listen<{ done: number; total: number }>('import-reading', (e) => cb(e.payload));
export const onAuthChanged = (cb: (a: Account) => void): Promise<UnlistenFn> =>
	listen<Account>('auth-changed', (e) => cb(e.payload));
export const onAccountElsewhere = (cb: () => void): Promise<UnlistenFn> =>
	listen('account-elsewhere', () => cb());
export const onAccountSelectionRequired = (cb: () => void): Promise<UnlistenFn> =>
	listen('account-selection-required', () => cb());
export interface PlaylistToggleEvent {
	playlistId: string;
	song: SongItem;
	added: boolean;
	setVideoId?: string;
}
export const onPlaylistToggled = (
	cb: (e: PlaylistToggleEvent) => void
): Promise<UnlistenFn> =>
	listen<PlaylistToggleEvent>('quick-playlist-toggled', (e) => cb(e.payload));
/**
 * Local music disappeared from disk. Fired when a play attempt finds nothing there, carrying the
 * song (and album, if that emptied it) so every view holding those ids can drop them at once.
 */
export const onLocalChanged = (cb: (removed: string[]) => void): Promise<UnlistenFn> =>
	listen<{ removed: string[] }>('local-changed', (e) => cb(e.payload.removed));
export const onDownloadsChanged = (cb: () => void): Promise<UnlistenFn> =>
	listen('downloads-changed', () => cb());
export const onDownloadProgress = (
	cb: (p: { videoId: string; kind: DownloadKind; progress: number }) => void
): Promise<UnlistenFn> =>
	listen<{ videoId: string; kind: DownloadKind; progress: number }>('download-progress', (e) =>
		cb(e.payload)
	);
export const onLoginError = (cb: (msg: string) => void): Promise<UnlistenFn> =>
	listen<string>('login-error', (e) => cb(e.payload));
export const onLoginDone = (cb: () => void): Promise<UnlistenFn> =>
	listen('login-done', () => cb());

// --- lyrics ---------------------------------------------------------------------------------
export interface LyricWord {
	text: string;
	start_ms: number;
	end_ms: number;
	/** Background vocals, with timings of their own; drawn smaller, under the lead (`lyricvoices.ts`). */
	bg?: boolean;
}
export interface LyricLine {
	/** Start cue in milliseconds; present ⇔ the line is synced. */
	time_ms?: number;
	end_time_ms?: number;
	text: string;
	words?: LyricWord[];
	translation?: string;
	/** Latin-script reading of `text` (#202). Word-timed only when Apple Music wrote it. */
	romanized?: string;
	romanized_words?: LyricWord[];
	/** Which singer: `v1`, `v2`, ... and `v1000` for everyone together. A second singer's lines
	 *  sit on the opposite side (`lyricvoices.ts`). */
	agent?: string;
}
export interface Lyrics {
	/** Attribution for the panel footer ("LRCLIB", "Source: Musixmatch", …). */
	source: string;
	/** Id of the provider that answered (`LyricsProvider.id`). */
	provider: string;
	synced: boolean;
	instrumental: boolean;
	lines: LyricLine[];
	/** The source was picked by hand for this song (or its timing nudged). */
	pinned: boolean;
	/** Timing nudge in ms, positive = lyrics later. */
	offset_ms: number;
}
// A type, not an interface: `invoke` takes a record, and only a type alias is assignable to one.
export type LyricsTrack = {
	videoId: string;
	title: string;
	artists: string;
	album?: string;
	duration?: number;
	/** Title and artist typed in the source picker, not the song's own. */
	searched?: boolean;
};
/** Cached on the Rust side, down the user's provider order. `null` = none found. `source` asks that
 *  one provider alone and caches nothing (the source picker's preview); it rejects when the
 *  provider couldn't be reached, which is not the same as it having no lyrics. */
export const getLyrics = (args: LyricsTrack & { source?: string }) =>
	invoke<Lyrics | null>('get_lyrics', args);
/** Keep `source`'s lyrics for this song, or (`null`) hand it back to the provider order. */
export const chooseLyricsSource = (args: LyricsTrack & { source: string | null }) =>
	invoke<Lyrics | null>('choose_lyrics_source', args);
/** A lyric in the app's language: one slot per line, null where there is nothing to add. Empty when
 *  it is already in that language. Rejects when nobody could translate it. */
export const translateLyrics = (videoId: string, lines: string[], locale: string) =>
	invoke<(string | null)[]>('translate_lyrics', { videoId, lines, locale });
export const setLyricsOffset = (videoId: string, offsetMs: number) =>
	invoke<void>('set_lyrics_offset', { videoId, offsetMs });
/** A position read from the player this instant and the wall-clock time (Unix ms) of the read:
 *  what the lyric editor places a tap with (`stampTap`). `null` with nothing loaded. */
export interface PlaybackClock {
	position: number;
	atMs: number;
	speed: number;
	paused: boolean;
}
export const playbackClock = () => invoke<PlaybackClock | null>('playback_clock');
export interface LyricsProvider {
	id: string;
	name: string;
	on: boolean;
}
/** Every provider in the user's order (setting `lyrics_providers`: ids, `-id` switched off). */
export const lyricsProviders = () => invoke<LyricsProvider[]>('lyrics_providers');

// --- Window ------------------------------------------------------------------------------------
/** Theater mode's fullscreen. Not `getCurrentWindow().setFullscreen` (#139): Windows needs the
 *  maximized state undone first and the frame recalculated after, in that order, on the main
 *  thread. Rust also puts the maximized state back when theater closes. */
export const theaterFullscreen = (on: boolean) => invoke<void>('theater_fullscreen', { on });

// --- Last.fm scrobbling ---------------------------------------------------------------------
export interface LastfmState {
	connected: boolean;
	username?: string | null;
	/** Set when a connect attempt failed (timeout, network, rejected) — show it as a toast. */
	error?: string | null;
}
export const lastfmStatus = () => invoke<LastfmState>('lastfm_status');
/** Opens the browser auth flow; the outcome arrives via onLastfmState, not this promise. */
export const lastfmConnect = () => invoke<void>('lastfm_connect');
/** Also cancels an in-flight connect (the auth poll checks and bails). */
export const lastfmDisconnect = () => invoke<void>('lastfm_disconnect');
export const onLastfmState = (cb: (s: LastfmState) => void): Promise<UnlistenFn> =>
	listen<LastfmState>('lastfm-state', (e) => cb(e.payload));
/** `Profile` in lastfm.rs. Counts are 0 when Last.fm left them out. */
export interface LastfmProfile {
	image: string | null;
	url: string | null;
	scrobbles: number;
	artists: number;
	tracks: number;
	/** Epoch seconds the account was created. */
	since: number;
}
/** `null` when not connected or Last.fm didn't answer. */
export const lastfmProfile = () => invoke<LastfmProfile | null>('lastfm_profile');
/** The track fields the scrobbler reads. A `SongItem` is one. */
export interface ScrobbleTrack {
	video_id: string;
	title: string;
	artists: string;
	album?: string | null;
	is_video?: boolean;
	/** Tells `resolve` which word YouTube joined the artists with in this language (#439). */
	artist_runs?: ArtistRun[];
}
/** `Resolved` in lastfm.rs: what a track scrobbles as, and which settings made it so. */
export interface ScrobblePreview {
	artist: string;
	title: string;
	album: string;
	skip: 'edit' | 'incomplete' | null;
	edit: number | null;
	split: boolean;
	rules: number[];
	errors: [number, string][];
}
/** `config` is the Scrobbling tab's state as JSON, saved or not. */
export const lastfmPreview = (config: string, track: ScrobbleTrack) =>
	invoke<ScrobblePreview>('lastfm_preview', { config, track });

// --- ListenBrainz scrobbling ----------------------------------------------------------------
// Same `ScrobbleTrack`/`ScrobblePreview` shapes as Last.fm: both services send what `resolve`
// in lastfm.rs computes. Only the account calls differ.
export interface ListenBrainzState {
	connected: boolean;
	username?: string | null;
	error?: string | null;
}
export const listenbrainzStatus = () => invoke<ListenBrainzState>('listenbrainz_status');
/** Validates the pasted user token and stores it. Rejects on a bad token or no network. */
export const listenbrainzConnect = (token: string, url?: string) =>
	invoke<void>('listenbrainz_connect', { token, url });
export const listenbrainzDisconnect = () => invoke<void>('listenbrainz_disconnect');
export const onListenBrainzState = (cb: (s: ListenBrainzState) => void): Promise<UnlistenFn> =>
	listen<ListenBrainzState>('listenbrainz-state', (e) => cb(e.payload));
/** Why ListenBrainz refuses listens (`problem` in listenbrainz.rs): `email` until the MetaBrainz
 *  email is verified, `rejected` for a token it no longer takes. `null` once one goes through. */
export type ListenBrainzProblem = 'email' | 'rejected';
export const onListenBrainzProblem = (
	cb: (p: ListenBrainzProblem | null) => void
): Promise<UnlistenFn> =>
	listen<ListenBrainzProblem | null>('listenbrainz-problem', (e) => cb(e.payload));
/** `Profile` in listenbrainz.rs. */
export interface ListenBrainzProfile {
	username: string;
	url: string;
	listens: number;
}
/** `readAt` in milliseconds; null when it was not read yet. */
export type ListenBrainzTaste = { enabled: boolean; readAt: number | null; artists: number };
export const listenbrainzTaste = () => invoke<ListenBrainzTaste>('listenbrainz_taste');
/** Answers once it has been read. */
export const setListenbrainzTaste = (enabled: boolean) =>
	invoke<ListenBrainzTaste>('set_listenbrainz_taste', { enabled });
/** `null` when not connected or ListenBrainz didn't answer. */
export const listenbrainzProfile = () => invoke<ListenBrainzProfile | null>('listenbrainz_profile');

export const getMatugenTheme = () => invoke<string | null>('get_matugen_theme');
export const onMatugenThemeChanged = (cb: (css: string | null) => void): Promise<UnlistenFn> =>
	listen<string | null>('matugen-theme-changed', (event) => cb(event.payload));
export const startMatugenWatcher = () => invoke<void>('start_matugen_watcher');
export const stopMatugenWatcher = () => invoke<void>('stop_matugen_watcher');

// --- License (license.rs) -------------------------------------------------------------------
export type LicenseState =
	| 'first_run'
	| 'demo'
	| 'demo_expired'
	| 'active'
	| 'expired'
	| 'needs_connection'
	| 'device_blocked';
export interface LicenseSnapshot {
	state: LicenseState;
	/** Whether the app opens and plays. */
	entitled: boolean;
	demoDaysLeft: number;
	/** Last four characters of the key this computer holds. The key itself never leaves Rust. */
	keyHint: string | null;
	/** A master key: pairs devices only by a typed code. */
	master: boolean;
	/** Why it is blocked, when no purchase email would solve it. */
	blocked: 'device_shared' | 'device_full' | 'other_account' | null;
}
/** What the server said about an activation. */
export type LicenseStatus =
	| 'active'
	| 'ended'
	| 'invalid_key'
	| 'device_mismatch'
	| 'device_shared'
	| 'device_full'
	| 'other_account'
	| 'email_mismatch'
	| 'network_error';
export interface LicenseLinkCode {
	code: string;
	/** The QR as an SVG path in a `qrSide` × `qrSide` viewBox, quiet zone included. */
	qrPath: string;
	qrSide: number;
	ttlMs: number;
}
export interface LicenseLinkEvent {
	code: string;
	step: 'waiting' | 'disconnected' | 'server_down' | 'expired' | 'used' | 'invalid' | 'received' | 'done';
	/** The phone's model. */
	from?: string;
	/** Absent when the phone had no license to send. */
	license?: LicenseStatus;
	/** Absent when the phone sent no Google session. */
	signedIn?: boolean;
}
export const licenseStatus = () => invoke<LicenseSnapshot>('license_status');
/** Asks the server now. */
export const licenseCheck = () => invoke<LicenseSnapshot>('license_check');
/** `false` when the server could not be reached. */
export const licenseStartDemo = () => invoke<boolean>('license_start_demo');
/** An empty key retries the one Rust already holds (`keyHint`) with this email. */
export const licenseActivate = (key: string, email: string) =>
	invoke<LicenseStatus>('license_activate', { key, email });
/** The license key on the clipboard, or `null` when what is there is anything else. */
export const licenseCopiedKey = () => invoke<string | null>('license_copied_key');
export const licenseLinkStart = () => invoke<LicenseLinkCode>('license_link_start');
/** Any link as a QR: an SVG path and the side of its square viewBox, quiet zone included. */
export const linkQr = (url: string) => invoke<[string, number] | null>('link_qr', { url });
export const licenseLinkStop = () => invoke<void>('license_link_stop');
export const onLicenseChanged = (cb: (s: LicenseSnapshot) => void): Promise<UnlistenFn> =>
	listen<LicenseSnapshot>('license-changed', (e) => cb(e.payload));
export const onLicenseLink = (cb: (e: LicenseLinkEvent) => void): Promise<UnlistenFn> =>
	listen<LicenseLinkEvent>('license-link', (e) => cb(e.payload));

// --- the user's other devices (devicesync/) ---

export interface SyncDevice {
	id: string;
	name: string;
	/** `phone`, `tablet`, `tv`, `pc`… whatever the device calls itself. */
	kind: string;
}
export interface SyncTrack {
	id: string;
	t: string;
	a: string;
	c: string;
}
/** The device in charge, and what it plays. */
export interface RemotePlayback {
	deviceId: string;
	deviceName: string;
	items: SyncTrack[];
	index: number;
	/** Paused: where it stopped. Playing: `null`, and `startedAt` is when the song began (Unix ms). */
	positionMs: number | null;
	startedAt: number | null;
	durationMs: number;
	playing: boolean;
	shuffle: boolean | null;
	/** 0 to 1000. */
	volume: number | null;
}
export interface LibrarySyncStatus {
	state: 'off' | 'waiting' | 'syncing' | 'synced' | 'failed' | 'full' | 'outdated';
	known: number;
	pending: number;
	/** Removals from other devices waiting for the user. */
	held: number;
	/** When it was last up to date, ms; 0 = not since the app started. */
	at: number;
}
export interface DeviceSyncStatus {
	library: LibrarySyncStatus | null;
	connection: 'off' | 'connecting' | 'connected';
	pairedBy: 'code' | 'license' | null;
	deviceId: string;
	deviceName: string;
	code: string | null;
	/** The pairing QR as an SVG path, and the side of its viewBox. */
	qr: { path: string; side: number } | null;
	devices: SyncDevice[];
	remote: RemotePlayback | null;
}
export type SyncNotice =
	| { kind: 'no_link' | 'not_connected' | 'take_refused' | 'nothing_playing' | 'local_file' }
	| { kind: 'no_answer' | 'queue_not_sent'; device: string }
	| { kind: 'queue_sent'; next: boolean };
/** `Order` in devicesync/mod.rs. */
export type SyncOrder =
	| { kind: 'toggle' | 'next' | 'prev' }
	| { kind: 'seek'; ms: number }
	| { kind: 'shuffle'; on: boolean | null }
	| { kind: 'volume'; level: number }
	| { kind: 'play_item' | 'like' | 'dislike'; id: string };

export const deviceSyncStatus = () => invoke<DeviceSyncStatus | null>('device_sync_status');
/** Joins the devices that share a code (typed, or the link in a pairing QR). Empty leaves them. */
export const deviceSyncSetCode = (code: string) => invoke<void>('device_sync_set_code', { code });
export const deviceSyncNewCode = () => invoke<void>('device_sync_new_code');
export const deviceSyncConfigure = (o: {
	name?: string;
	auto?: boolean;
	handoff?: boolean;
	library?: boolean;
}) => invoke<void>('device_sync_configure', o);
/** Answers the removals held back: apply them here, or give those things back to the others. */
export const deviceSyncResolve = (apply: boolean) =>
	invoke<void>('device_sync_resolve', { apply });
/** Another device changed the playlists or the history here. */
export const onPlaylistsSynced = (cb: () => void): Promise<UnlistenFn> =>
	listen('playlists-synced', () => cb());
export const deviceSyncControl = (order: SyncOrder) => invoke<void>('device_sync_control', { order });
/** "Continue here". */
export const deviceSyncTake = (device: string) => invoke<void>('device_sync_take', { device });
/** Sends what plays here to another device. */
export const deviceSyncSend = (device: string) => invoke<void>('device_sync_send', { device });
export const onDeviceSync = (cb: (s: DeviceSyncStatus) => void): Promise<UnlistenFn> =>
	listen<DeviceSyncStatus>('device-sync', (e) => cb(e.payload));
export const onDeviceSyncNotice = (cb: (n: SyncNotice) => void): Promise<UnlistenFn> =>
	listen<SyncNotice>('device-sync-notice', (e) => cb(e.payload));
// --- discovering music (src-tauri/src/discover) ------------------------------------------------

/** The songs of a list its shuffle already played in the current lap. */
export const shuffleHeard = (sourceId: string, items: SongItem[]) =>
	invoke<string[]>('shuffle_heard', { sourceId, items });
export const restartShuffle = (sourceId: string, items: SongItem[]) =>
	invoke<void>('restart_shuffle', { sourceId, items });
/** A song counted as heard, or a lap started over, here or on another device. */
export const onShuffleMemory = (cb: () => void): Promise<UnlistenFn> =>
	listen('shuffle-memory-changed', () => cb());

/** How many songs of the list and how many new ones the mix is made of. */
export interface SmartMix {
	own: number;
	suggestions: number;
}
/** `items` is the whole list. With no suggestions nothing plays: the caller shuffles the list. */
export const playSmartMix = (items: SongItem[], sourceId: string, sourceName?: string) =>
	invoke<SmartMix>('play_smart_mix', { items, sourceId, sourceName });
export const removeSuggestions = () => invoke<void>('remove_suggestions');
/** The suggestion was added to the list: it is one of its songs now. */
export const keepSuggestion = (videoId: string) => invoke<void>('keep_suggestion', { videoId });

export interface Release {
	id: string;
	artistId: string;
	artist: string;
	title: string;
	kind: 'single' | 'ep' | 'album';
	/** `YYYY-MM-DD`; absent when only the year is known. */
	date?: string | null;
	albumId?: string | null;
	thumbnail?: string | null;
}
export interface Radar {
	out: Release[];
	upcoming: Release[];
	following: number;
	refreshing: boolean;
	/** Unix seconds. */
	updatedAt?: number | null;
}
export const getRadar = () => invoke<Radar>('get_radar');
export const refreshRadar = () => invoke<Radar>('refresh_radar');
/** Tell the radar who is saved on this machine; the account's artists it reads itself. */
export const followInRadar = (saved: { id: string; name: string }[]) =>
	invoke<Radar>('follow_in_radar', { saved });
export const onRadarChanged = (cb: () => void): Promise<UnlistenFn> =>
	listen('radar-changed', () => cb());

export interface Station {
	id: string;
	name: string;
	url: string;
	icon?: string | null;
	country: string;
	language: string;
	tags: string[];
	codec: string;
	bitrate: number;
	votes: number;
	clicks: number;
	works: boolean;
}
export type StationCategory = 'popular' | 'music' | 'rock' | 'jazz' | 'news' | 'worldwide';
export interface StationPage {
	stations: Station[];
	next?: number | null;
}
export interface KeptStations {
	favorites: Station[];
	recent: Station[];
}
export const keptStations = () => invoke<KeptStations>('kept_stations');
export const browseStations = (
	category: StationCategory,
	country: string | null,
	language: string,
	offset: number
) => invoke<StationPage>('browse_stations', { category, country, language, offset });
export const searchStations = (query: string, offset: number) =>
	invoke<StationPage>('search_stations', { query, offset });
/** Two-letter codes, the countries with most stations first. */
export const stationCountries = () => invoke<string[]>('station_countries');
export const playStation = (station: Station) => invoke<KeptStations>('play_station', { station });
export const favoriteStation = (station: Station, on: boolean) =>
	invoke<KeptStations>('favorite_station', { station, on });

export interface RecognizedSong {
	id: number;
	/** Unix seconds. */
	at: number;
	title: string;
	artist: string;
	album?: string | null;
	cover?: string | null;
}
export type Recognition =
	| { kind: 'found'; song: RecognizedSong }
	| { kind: 'unknown' | 'silent' | 'offline' };
/** `sound`: base64 of 16-bit mono samples at 16 kHz. */
export const recognizeSong = (sound: string) => invoke<Recognition>('recognize_song', { sound });
export const findSong = (title: string, artist: string) =>
	invoke<SongItem | null>('find_song', { title, artist });
export const recognizedSongs = () => invoke<RecognizedSong[]>('recognized_songs');
/** One, or all of them. */
export const forgetRecognized = (id?: number) =>
	invoke<RecognizedSong[]>('forget_recognized', { id });

export interface PlaylistEditPlan {
	/** Places in the list that was sent. */
	remove: number[];
	add: SongItem[];
	skipped: number;
}
/** Rejects with `busy` (the AI can't be asked now) or `unclear` (it proposed nothing). */
export const planPlaylistEdit = (songs: SongItem[], wish: string) =>
	invoke<PlaylistEditPlan>('plan_playlist_edit', { songs, wish });

export interface LearnedArtist {
	id?: string | null;
	name: string;
	pinned: boolean;
	less: boolean;
}
export interface MyTaste {
	artists: LearnedArtist[];
	styles: { name: string; percent: number }[];
	day: { name: 'morning' | 'afternoon' | 'night' | 'late'; percent: number }[];
	maxPins: number;
	/** The same in a few sentences (`tastesummary.ts`); null while there are too few plays. */
	summary: TasteSummary | null;
}
export interface FavouriteArtist {
	id: string | null;
	name: string;
	plays: number;
	/** The cover of their most heard song. */
	thumbnail: string | null;
}
export interface TasteSummary {
	/** Nearly always one style, between two, or a bit of everything. */
	focus: 'one' | 'two' | 'many' | null;
	styles: string[];
	artists: FavouriteArtist[];
	/** 1990 for the nineties. */
	decades: number[];
	part: 'morning' | 'afternoon' | 'night' | 'late' | null;
	newArtist: FavouriteArtist | null;
	plays: number;
}
export type TasteCorrection = 'pin' | 'unpin' | 'less' | 'enough' | 'forget';
/** The genres to choose from (`discover.genres.<id>`) and the ones chosen. */
export const likedGenres = () => invoke<{ offered: string[]; picked: string[] }>('liked_genres');
export const setLikedGenres = (genres: string[]) => invoke<void>('set_liked_genres', { genres });
export const artistsOfGenres = (genres: string[]) =>
	invoke<BrowseItem[]>('artists_of_genres', { genres });
export const followForTaste = (artists: [string, string][]) =>
	invoke<void>('follow_for_taste', { artists });
export const myTaste = () => invoke<MyTaste>('my_taste');
/** `null` when no more artists can be pinned. */
export const correctTaste = (artist: LearnedArtist, correction: TasteCorrection) =>
	invoke<MyTaste | null>('correct_taste', { id: artist.id, name: artist.name, correction });

// --- Podcasts (podcast.rs) ------------------------------------------------------------------
/** `Show` in podcast.rs. `id` is the feed's address too; `artworkUrl` is empty when unknown. */
export interface PodcastShow {
	id: string;
	title: string;
	author: string;
	artworkUrl: string;
	feedUrl: string;
}
export interface PodcastEpisode {
	/** The audio's address, which is also the episode's song id once it plays. */
	id: string;
	title: string;
	videoUrl?: string | null;
	artworkUrl: string;
	durationSec?: number | null;
	season?: number | null;
	episode?: number | null;
}
/** How far an episode was heard. */
export interface PodcastProgress {
	audioUrl: string;
	positionMs: number;
	durationMs: number;
	finished: boolean;
	updatedAt: number;
	title: string;
	showTitle: string;
	artworkUrl: string;
	feedUrl: string;
}
export interface PodcastState {
	pinned: PodcastShow[];
	/** Newest first. */
	progress: PodcastProgress[];
	/** The country picked for the charts, or null until one is. */
	region: string | null;
}
export const podcastState = () => invoke<PodcastState>('podcast_state');
export const podcastSearch = (query: string) => invoke<PodcastShow[]>('podcast_search', { query });
/** The most played shows of an Apple genre in a two-letter country. */
export const podcastTop = (genre: number, country: string) =>
	invoke<PodcastShow[]>('podcast_top', { genre, country });
/** A show's episodes; `show` comes back with what the feed knew and we didn't. */
export const podcastEpisodes = (show: PodcastShow) =>
	invoke<{ show: PodcastShow; episodes: PodcastEpisode[] }>('podcast_episodes', { show });
/** Saves the show or takes it out. Resolves to the saved shows. */
export const podcastTogglePin = (show: PodcastShow) =>
	invoke<PodcastShow[]>('podcast_toggle_pin', { show });
export const podcastSetRegion = (code: string) => invoke<void>('podcast_set_region', { code });
/** Plays the show from `episodes[index]`, where it was left, and on through the rest. */
export const podcastPlay = (show: PodcastShow, episodes: PodcastEpisode[], index: number) =>
	invoke<void>('podcast_play', { show, episodes, index });
/** Plays one episode that was started before, from its minute. */
export const podcastResume = (url: string) => invoke<void>('podcast_resume', { url });
export const onPodcastsChanged = (cb: () => void): Promise<UnlistenFn> =>
	listen('podcasts-changed', () => cb());

// --- Ask for music -----------------------------------------------------------------------------

/** Which songs a request may use: any, by artists you play, or new to you. */
export type MusicFocus = 'all' | 'familiar' | 'discover';
/** Why a song is there. */
export type MusicReason = 'played' | 'knownArtist' | 'newToYou';

export interface MusicUnderstood {
	styles: string[];
	excluded: string[];
	live: 'live' | 'noLive' | null;
	christian: boolean;
	secular: boolean;
	/** ISO 639-1. */
	language: string | null;
	years: [number, number] | null;
	era: 'old' | 'new' | null;
	best: boolean;
	count: number | null;
	likeArtist: string | null;
}

/** The latest request that found music. Field by field in `request/session.rs`. */
export interface MusicFound {
	title: string;
	songs: SongItem[];
	sourceId: string;
	filling: boolean;
	saved: boolean;
	focus: MusicFocus;
	relaxed: boolean;
	chip: MusicFocus;
	fixedFocus: boolean;
	typed: string;
	said: string;
	understood: MusicUnderstood | null;
	reasons: Record<string, MusicReason>;
	oneArtist: boolean;
	offersMood: boolean;
	other:
		| { kind: 'notAsked' | 'loading' | 'empty' }
		| { kind: 'ready'; songs: SongItem[]; saved: boolean; sourceId: string };
}

export interface MusicRequest {
	phase: { kind: 'idle' | 'empty' | 'unreachable' } | { kind: 'working'; done: number; total: number };
	/** While it works: music it has come across, not all of which it will play. */
	seen?: SongItem[];
	found: MusicFound | null;
	history: string[];
}

export interface MusicSuggestion {
	kind: 'artist' | 'song';
	title: string;
	artists: string;
	thumbnail: string | null;
	/** The request with this name written in it. */
	text: string;
}

export const getMusicRequest = () => invoke<MusicRequest>('music_request');
export const onMusicRequest = (cb: (r: MusicRequest) => void): Promise<UnlistenFn> =>
	listen<MusicRequest>('music-request', (e) => cb(e.payload));
/** Plays as soon as it finds music. */
export const askForMusic = (text: string, focus: MusicFocus) =>
	invoke<void>('ask_for_music', { text, focus });
export const cancelMusicRequest = () => invoke<void>('cancel_music_request');
/** Look for a second list for the request on screen. */
export const otherMusicRequest = () => invoke<void>('other_music_request');
export const saveMusicRequest = (other: boolean) => invoke<void>('save_music_request', { other });
export const leaveOutOfMusicRequest = (videoId: string) =>
	invoke<void>('leave_out_of_music_request', { videoId });
export const dismissMusicRequest = () => invoke<void>('dismiss_music_request');
/** Without `text`, the whole history. */
export const forgetMusicRequest = (text?: string) =>
	invoke<void>('forget_music_request', { text });
export const suggestForMusicRequest = (text: string, picked: string) =>
	invoke<MusicSuggestion[]>('suggest_for_music_request', { text, picked });
/** What was dictated, with the names in it as they are written. */
export const heardMusicRequest = (text: string) => invoke<string>('heard_music_request', { text });

// --- Dictating a request (Rust `dictation.rs`) ---

/** The speech recognizer, which is downloaded once. */
export type SpeechModel =
	| { kind: 'unsupported' | 'ready' }
	| { kind: 'missing'; size: number; error: 'network' | 'verify' | 'disk' | 'failed' | null }
	| { kind: 'downloading'; done: number; size: number };

export type Heard = { id: number } & (
	| { kind: 'text' | 'done'; text: string }
	| { kind: 'nothing' | 'failed' }
);

export const getSpeechModel = () => invoke<SpeechModel>('dictation_model');
export const downloadSpeechModel = () => invoke<void>('dictation_download');
export const cancelSpeechModel = () => invoke<void>('dictation_cancel_download');
export const onSpeechModel = (cb: (m: SpeechModel) => void): Promise<UnlistenFn> =>
	listen<SpeechModel>('dictation-model', (e) => cb(e.payload));
/** Pauses the music. `rate`: of the samples that `feedDictation` will take. */
export const startDictation = (rate: number, hint: string) =>
	invoke<number>('dictation_start', { rate, hint });
/** `false` once that dictation is over. */
export const feedDictation = (id: number, audio: string) =>
	invoke<boolean>('dictation_feed', { id, audio });
/** Without waiting for the silence. */
export const finishDictation = (id: number) => invoke<void>('dictation_finish', { id });
export const stopDictation = (id: number) => invoke<void>('dictation_stop', { id });
export const onHeard = (cb: (h: Heard) => void): Promise<UnlistenFn> =>
	listen<Heard>('dictation', (e) => cb(e.payload));
/** A picture the webview could not load, fetched by the app instead. */
export const fetchCover = (url: string) => invoke<ArrayBuffer>('fetch_cover', { url });
