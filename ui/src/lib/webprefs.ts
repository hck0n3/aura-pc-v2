// The webview's own preferences, which live in localStorage and nowhere else: the theme and
// appearance, the zoom, the locale, the lyrics and track-list choices. These are what a backup
// carries under Settings and what a restore writes back.
// Rust holds the same list (`backup.rs`, WEB_KEYS), so a file can't plant any other key.
//
// An allow list, not everything localStorage holds: the mood-art covers and the page cache rebuild
// themselves, and the rest is where this session got to. Each key is written by the module named beside it, and `webprefs.check.ts` fails
// once a key stops being written anywhere, which is what renaming one looks like from here.
export const WEB_PREF_KEYS = [
	'mode-watcher-mode', // mode-watcher's own: light, dark or system
	'primary-theme', // theme.svelte.ts
	'custom-theme', // theme.svelte.ts
	'appearance', // theme.svelte.ts
	'zoom', // zoom.svelte.ts
	'aura_locale', // i18n.svelte.ts
	'aura:personal', // player.svelte.ts: pinned playlists and saved items
	'sidebar_collapsed', // player.svelte.ts
	'track_columns', // components/TrackColumns.svelte
	'lyrics_size', // components/LyricsView.svelte
	'lyrics_romanized', // components/LyricsView.svelte
	'lyrics_translated', // components/LyricsView.svelte
	'playlist_sort', // routes/playlist/[id]/+page.svelte
	'new_playlist_where', // components/NewPlaylistDialog.svelte
	'playlist_suggestions_hidden', // components/PlaylistSuggestions.svelte
	'aura:effect-presets' // effect-presets.ts
] as const;

/** The preferences this webview holds now, keyed the way localStorage keys them. */
export function readWebPrefs(): Record<string, string> {
	const out: Record<string, string> = {};
	for (const key of WEB_PREF_KEYS) {
		const value = localStorage.getItem(key);
		if (value !== null) out[key] = value;
	}
	return out;
}

/** The one way to write a key of the list above. */
export function setWebPref(key: (typeof WEB_PREF_KEYS)[number], value: string): void {
	localStorage.setItem(key, value);
}
