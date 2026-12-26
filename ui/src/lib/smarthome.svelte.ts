// The shelves Aura makes for Home: when each group is asked for and what it is called. Rust keeps the
// ones that cost requests for the day, so asking on every visit is cheap. A group that fails leaves
// what it had: nothing here can fail the page.
import * as api from './api';
import type { SmartGroup, SmartShelf } from './api';
import { asSong } from './browse';
import { quickPicks } from './foryou.svelte';
import { hiddenArtist, seen } from './hidden.svelte';
import { currentLocale, t, type TranslationKey } from './i18n.svelte';
import { openPlayer, playback, toast } from './player.svelte';
import { blockOf, countryOf, isSmartKey, SMART_BLOCKS, type SmartKey } from './smarthome';

export const smartHome = $state({
	groups: {} as Partial<Record<SmartGroup, SmartShelf[]>>,
	/** The mix of your taste is being put together. */
	mixing: false
});

/** What this computer knows by itself first, then the ones that ask YouTube, one at a time. */
const ORDER: SmartGroup[] = ['local', 'seasonal', 'mixes', 'daily', 'weekly', 'similar'];

/** Read them all but those whose sections are switched off. Returns what stops it. */
export function loadSmartHome(hidden: { has(key: string): boolean }): () => void {
	let gone = false;
	const wanted = (group: SmartGroup) =>
		(Object.keys(SMART_BLOCKS) as SmartKey[]).some(
			(key) => SMART_BLOCKS[key] === group && !hidden.has(key)
		);
	(async () => {
		for (const group of ORDER) {
			if (gone) return;
			if (!wanted(group)) continue;
			const found = await api
				.homeShelves(group, currentLocale.id === 'es', countryOf(navigator.language))
				.catch(() => null);
			if (found) smartHome.groups[group] = found;
		}
	})();
	return () => (gone = true);
}

/** The shelves without what is hidden, nor one about an artist who is. */
const allowed = (shelves: SmartShelf[] = []): SmartShelf[] =>
	shelves
		.filter((s) => !hiddenArtist(null, s.name))
		.map((s) => ({ ...s, items: seen(s.items) }))
		.filter((s) => s.items.length);

export const shelvesOf = (key: string): SmartShelf[] =>
	isSmartKey(key)
		? allowed(smartHome.groups[SMART_BLOCKS[key]]).filter((s) => blockOf(s) === key)
		: [];

/** Ours of the forgotten songs, for a feed that brings none. */
export const ownForgotten = (): SmartShelf | undefined =>
	allowed(smartHome.groups.local).find((s) => s.id === 'forgotten');

export const smartTitle = (key: SmartKey): string =>
	t(`home.smart.${key.slice(1)}` as TranslationKey);

/** 0 is Monday, as Rust counts. 1 January 2024 was one. */
function weekday(day: number): string {
	const name = new Date(2024, 0, 1 + day).toLocaleDateString(currentLocale.id, { weekday: 'long' });
	return name.charAt(0).toLocaleUpperCase(currentLocale.id) + name.slice(1);
}

export function shelfTitle(shelf: SmartShelf): string {
	const name = shelf.name ?? '';
	switch (shelf.id) {
		case 'daily_mix':
			return t('home.smart.daily_mix', { name });
		case 'seasonal':
			return t(`home.seasons.${name}` as TranslationKey);
		case 'part_mix':
			return t(`home.part_mixes.${name}` as TranslationKey);
		case 'style_mix':
			return t('home.smart.style_mix_of', { name });
		case 'last_year':
			return t('home.smart.last_year_of', { name });
		case 'similar':
			return t('home.smart.similar_to', { name });
		case 'forgotten':
			return t('home.forgotten_favourites');
		case 'day_mix': {
			const [number, part] = name.split(':');
			const day = t(`home.day_parts.${part}` as TranslationKey, { day: weekday(Number(number)) });
			const kind = shelf.label?.praise ? t('home.smart.praise') : shelf.label?.style;
			if (!kind) return day;
			const music = shelf.label?.calm ? t('home.smart.calm', { name: kind }) : kind;
			return t('home.smart.named', { day, music });
		}
		default:
			return t(`home.smart.${shelf.id}` as TranslationKey);
	}
}

export function playShelf(shelf: SmartShelf, start = 0): void {
	const songs = shelf.items.filter((i) => i.kind === 'song').map(asSong);
	openPlayer();
	api
		.playPlaylist(songs, start, undefined, shelfTitle(shelf))
		.catch((e) => toast.error(String(e)));
}

/** "Mezcla de tu gusto": the listener's own songs, those longest without a turn first. */
export async function playTasteMix(): Promise<void> {
	if (smartHome.mixing) return;
	smartHome.mixing = true;
	try {
		const songs = await api.tasteMix(playback.now?.videoId);
		if (!songs.length) {
			toast.info(t('home.smart.taste_mix_short'));
			return;
		}
		openPlayer();
		await api.playPlaylist(songs, 0, undefined, t('home.smart.taste_mix'));
	} catch (e) {
		toast.error(String(e));
	} finally {
		smartHome.mixing = false;
	}
}

let lastShown = '';
/** The quick picks on screen count as shown once a visit. */
export function noteShown(): void {
	const ids = quickPicks().slice(0, 8).map((s) => s.video_id);
	if (!ids.length || ids.join() === lastShown) return;
	lastShown = ids.join();
	api.homeShown(ids).catch(() => {});
}
