import type { BrowseItem } from './api';
import { t } from './i18n.svelte';
import { ownedByUser } from './player.svelte';
import { lastCount } from './trackcount';

/** What goes under a playlist's name on a card, as on Android: "Playlist · 36 songs". Only for the
 *  listener's own, whose line always ends in the count. YouTube's stays on anyone else's, where the
 *  number can be of views. */
export function playlistLine(item: BrowseItem): string | undefined {
	const count = ownedByUser(item) ? lastCount(item.subtitle) : undefined;
	if (count === undefined) return item.subtitle;
	const songs = count === 1 ? t('library.songs_count_one') : t('library.songs_count', { count });
	return `${t('common.playlist_singular')} · ${songs}`;
}
