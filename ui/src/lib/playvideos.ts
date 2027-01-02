// Playing music videos picked as videos: with their picture, whatever the settings say so far.
import * as api from './api';
import type { SongItem } from './api';
import { openPlayer, playSong, prefs } from './player.svelte';
import { video } from './video.svelte';

/**
 * Turn the picture on. Music videos come turned off, and with them on, a song that has a video would
 * play as the video: someone who picked one video did not ask for that, so songs stay songs unless
 * they already chose otherwise.
 */
async function showPictures() {
	video.want = true;
	if (prefs.musicVideos) return;
	const chosen = (await api.getSettings()).videos_first;
	if (chosen === undefined) await api.setSetting('videos_first', 'false');
	await api.setSetting('music_videos', 'true');
	prefs.musicVideos = true;
}

/** Play the videos of a shelf from `start` on. */
export async function playVideos(videos: SongItem[], start: number, title?: string) {
	// Without the setting they still play, as sound.
	await showPictures().catch(() => {});
	if (videos.length === 1) return playSong(videos[0]);
	openPlayer();
	return api.playPlaylist(videos, start, undefined, title);
}
