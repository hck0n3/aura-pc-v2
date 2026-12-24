// The podcasts the user keeps, shared by the podcast page and home: saved shows, how far each
// episode was heard and the country of the charts. SQLite owns all of it (podcast.rs); this is a
// copy that follows it while a screen that shows it is open.
import * as api from './api';
import type { PodcastProgress, PodcastShow } from './api';
import { toast } from './player.svelte';

export const podcasts = $state({
	loaded: false,
	pinned: [] as PodcastShow[],
	progress: [] as PodcastProgress[],
	region: null as string | null
});

async function refresh() {
	try {
		const s = await api.podcastState();
		// Asked again every few seconds while an episode plays, when only `progress` has moved: the
		// same shows are left alone, so home doesn't redraw its row for nothing.
		if (JSON.stringify(s.pinned) !== JSON.stringify(podcasts.pinned)) podcasts.pinned = s.pinned;
		podcasts.progress = s.progress;
		podcasts.region = s.region;
	} catch {
		// Nothing stored that can be read: the screens show what they fetch.
	} finally {
		podcasts.loaded = true;
	}
}

/** For `onMount`: load it, and keep it current until the component goes. */
export function watchPodcasts(): () => void {
	refresh();
	const off = api.onPodcastsChanged(refresh);
	return () => {
		off.then((f) => f());
	};
}

export const isPinned = (feedUrl: string) => podcasts.pinned.some((s) => s.feedUrl === feedUrl);

export async function togglePin(show: PodcastShow) {
	try {
		podcasts.pinned = await api.podcastTogglePin(show);
	} catch (e) {
		toast.error(String(e));
	}
}
