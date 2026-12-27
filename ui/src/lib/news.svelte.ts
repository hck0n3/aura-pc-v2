// What's new, once, on the first start of an updated Aura. As in Aura for Android: a new install is
// told nothing, and notes that can't be read now (offline) are kept for a later start.
import { getVersion } from '@tauri-apps/api/app';
import { getSettings, releaseNotes, setSetting } from './api';
import { logUi } from './errlog';
import { isGuest } from './guest';
import { newsItems, type NewsItem } from './newsitems';
import { newsDue } from './version';

export const news = $state({
	shown: null as { version: string; items: NewsItem[] } | null,
	/** The update found a guest in: they are asked first whether to go back to the owner's profile. */
	asGuest: false,
});

const markSeen = (version: string) => setSetting('seen_version', version).catch(() => {});

export async function loadNews() {
	try {
		const current = await getVersion();
		const due = newsDue((await getSettings()).seen_version, current);
		if (due === 'nothing') return;
		if (due === 'show') {
			news.asGuest = isGuest;
			const items = newsItems((await releaseNotes()).find((r) => r.version === current)?.body ?? '');
			if (items.length) {
				news.shown = { version: current, items };
				return;
			}
		}
		await markSeen(current);
	} catch (e) {
		logUi('warn', `what's new not loaded, will retry on the next start: ${String(e)}`);
	}
}

export function closeNews() {
	if (news.shown) void markSeen(news.shown.version);
	news.shown = null;
}
