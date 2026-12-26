// What's new, once, on the first start of an updated Aura. As in Aura for Android: a new install is
// told nothing, and notes that can't be read now (offline) are kept for a later start.
import { getVersion } from '@tauri-apps/api/app';
import { getSettings, releaseNotes, setSetting } from './api';
import { logUi } from './errlog';
import { newsItems, type NewsItem } from './newsitems';
import { newsDue } from './version';

export const news = $state({ shown: null as { version: string; items: NewsItem[] } | null });

const markSeen = (version: string) => setSetting('seen_version', version).catch(() => {});

export async function loadNews() {
	try {
		const current = await getVersion();
		const due = newsDue((await getSettings()).seen_version, current);
		if (due === 'nothing') return;
		if (due === 'show') {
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
