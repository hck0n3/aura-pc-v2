// The screen side of "Ask for music", without any UI: which ideas it offers and what a change of
// filter does. The rules are Aura Android's (`AuraMusicRequest.kt`).
import type { MusicFocus, MusicFound } from './api';
import type { TranslationKey } from './i18n.svelte';

/** A ready-made request: its words, and the artist it names if any. */
export interface Idea {
	key: TranslationKey;
	artist?: string;
}

const MOMENTS: TranslationKey[] = [
	'request.suggestion_study',
	'request.suggestion_gym',
	'request.suggestion_sleep',
	'request.suggestion_drive',
	'request.suggestion_party',
	'request.suggestion_focus',
	'request.suggestion_rain',
	'request.suggestion_sunday',
	'request.suggestion_cleaning',
	'request.suggestion_throwback',
	'request.suggestion_deepcuts',
	'request.suggestion_worship',
	'request.suggestion_new'
];
const MOMENTS_SHOWN = 6;

/** The YouTube category each moment takes its photo from, and the words of the shelf wanted in it.
 *  Read off the live page 2026-12-25. */
const CATEGORIES: Partial<Record<TranslationKey, { params: string; words?: string[] }>> = {
	'request.suggestion_study': { params: 'ggMPOg1uX0NvNGNhWThMYWRh' },
	'request.suggestion_focus': { params: 'ggMPOg1uX0NvNGNhWThMYWRh' },
	'request.suggestion_gym': { params: 'ggMPOg1uXzIxYkNac21YZ2Z0' },
	'request.suggestion_sleep': { params: 'ggMPOg1uX1MxaFQ3Z0JMZkN4' },
	'request.suggestion_drive': { params: 'ggMPOg1uX044Z2o5WERLckpU' },
	'request.suggestion_party': { params: 'ggMPOg1uX2w1aW1CRDFTSUNo' },
	'request.suggestion_morning': { params: 'ggMPOg1uXzZQbDB5eThLRTQ3' },
	'request.suggestion_afternoon': { params: 'ggMPOg1uX1JOQWZFeDByc2Jm' },
	'request.suggestion_night': { params: 'ggMPOg1uX1JCQnB2QXVYVEIz' },
	'request.suggestion_rain': { params: 'ggMPOg1uX3NISTh4UmtWcFgz' },
	'request.suggestion_sunday': { params: 'ggMPOg1uX1JOQWZFeDByc2Jm' },
	'request.suggestion_cleaning': { params: 'ggMPOg1uX2lRZUZiMnNrQnJW' },
	'request.suggestion_throwback': { params: 'ggMPOg1uX3NjZllsNGVEMkZo', words: ['2000', '00s'] },
	'request.suggestion_deepcuts': { params: 'ggMPOg1uX21NWWpBbU01SDgy' },
	'request.suggestion_worship': { params: 'ggMPOg1uX3E1VnpSRHhLVElG' },
	'request.suggestion_new': { params: 'ggMPOg1uX1BmNzc2V2p0YXJ5' }
};
export const categoryOf = (key: TranslationKey) => CATEGORIES[key];

/** Whose photo a moment may carry: those the listener plays first, then those with most songs in it. */
export function facesOf<T extends { id: string }>(artists: T[], played: string[]): T[] {
	const known = artists.filter((a) => played.includes(a.id));
	return [...known, ...artists.filter((a) => !played.includes(a.id))];
}

/** Something like what is playing, the time of day, then a few moments at random. */
export function ideas(artist: string | undefined, hour: number, random = Math.random): Idea[] {
	const daypart: TranslationKey =
		hour >= 5 && hour < 12
			? 'request.suggestion_morning'
			: hour >= 12 && hour < 19
				? 'request.suggestion_afternoon'
				: 'request.suggestion_night';
	const pool = [...MOMENTS];
	const picked = Array.from(
		{ length: MOMENTS_SHOWN },
		() => pool.splice(Math.floor(random() * pool.length), 1)[0]
	);
	return [
		...(artist ? [{ key: 'request.suggestion_like_artist' as const, artist }] : []),
		{ key: daypart },
		...picked.map((key) => ({ key }))
	];
}

/** Ways to adjust the result: each is sent as a request of its own, and read as a follow-up. */
export function refinements(found: MusicFound, artist: string | undefined): Idea[] {
	return [
		...(found.offersMood
			? [{ key: 'request.refine_upbeat' as const }, { key: 'request.refine_calm' as const }]
			: []),
		{ key: 'request.refine_hits' },
		{ key: 'request.refine_newer' },
		...(artist ? [{ key: 'request.refine_artist' as const, artist }] : [])
	];
}

/** Whether the field still holds the request on screen, or nothing. */
function sameRequest(found: MusicFound, field: string): boolean {
	return ['', found.typed, found.said].includes(field.trim());
}

/** The words of the request on screen decide its filter, so the chips do not move over it. */
export function chipFixed(found: MusicFound | null, field: string): boolean {
	return !!found?.fixedFocus && sameRequest(found, field);
}

/** What to ask again when the filter changes under a result, if anything. */
export function askAgain(
	found: MusicFound | null,
	focus: MusicFocus,
	field: string
): string | undefined {
	if (!found || found.fixedFocus || found.chip === focus || !sameRequest(found, field)) return;
	return found.typed || undefined;
}
