// The shelves Aura makes for Home by itself: which block each belongs to, where the blocks sit, and
// what turns their places a little every day. Pure; `smarthome.check.ts` runs it under plain node.
// What is in them comes from Rust (`smart_home/`), the same rules as Aura on Android.
import type { SmartGroup, SmartShelf } from './api';

/** Home's own sections, in the order they sit on a home nobody has arranged. */
export const SMART_BLOCKS = {
	'@mixes': 'mixes',
	'@seasonal': 'seasonal',
	'@day_mix': 'local',
	'@weekly': 'weekly',
	'@daily': 'daily',
	'@on_repeat': 'local',
	'@style_mix': 'local',
	'@one_year_ago': 'local',
	'@last_year': 'local',
	'@similar': 'similar'
} as const satisfies Record<string, SmartGroup>;
export type SmartKey = keyof typeof SMART_BLOCKS;

export const isSmartKey = (key: string): key is SmartKey => Object.hasOwn(SMART_BLOCKS, key);

/** The block a shelf is drawn in. Ours of the forgotten songs stands in for YouTube's. */
export function blockOf(shelf: SmartShelf): string {
	switch (shelf.id) {
		case 'daily_mix':
			return '@mixes';
		case 'part_mix':
			return '@day_mix';
		default:
			return `@${shelf.id}`;
	}
}

/** The sections that trade places from one day to the next. */
const FREE = new Set([
	'@mixes',
	'@day_mix',
	'@on_repeat',
	'@style_mix',
	'@podcasts',
	'@one_year_ago',
	'@last_year',
	'@forgotten'
]);

/** Different for every key and day, the same all day. */
function draw(key: string, day: number): number {
	let h = 2166136261 ^ day;
	for (const c of key) h = Math.imul(h ^ c.charCodeAt(0), 16777619);
	h = Math.imul(h ^ (h >>> 15), 2246822507);
	return (h ^ (h >>> 13)) >>> 0;
}

/**
 * Today's order: the free sections shuffled among their own places, the rest where they were, and
 * the time of the year always right after the mixes.
 */
export function rotate<T extends { key: string }>(blocks: T[], day: number): T[] {
	const turned = blocks
		.filter((b) => FREE.has(b.key))
		.sort((a, b) => draw(a.key, day) - draw(b.key, day));
	const out = blocks.map((b) => (FREE.has(b.key) ? turned.shift()! : b));
	const season = out.find((b) => b.key === '@seasonal');
	if (!season || !out.some((b) => b.key === '@mixes')) return out;
	const rest = out.filter((b) => b !== season);
	rest.splice(rest.findIndex((b) => b.key === '@mixes') + 1, 0, season);
	return rest;
}

/** "es-HN" says Honduras; a bare "es" says nothing. */
export function countryOf(language: string): string | undefined {
	return language.split('-').find((part, i) => i > 0 && /^[A-Za-z]{2}$/.test(part))?.toUpperCase();
}
