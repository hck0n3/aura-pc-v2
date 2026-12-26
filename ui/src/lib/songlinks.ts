import type { ArtistRun } from './api';

/** An artist line some name of which leads to its page, or `undefined`. */
export const linked = (runs?: ArtistRun[]): ArtistRun[] | undefined =>
	runs?.some((r) => r.id) ? runs : undefined;

const key = (name: string) =>
	name
		.normalize('NFD')
		.replace(/\p{Mn}/gu, '')
		.toLowerCase()
		.trim();
/** The same artist's name, accents and capitals aside. */
export const sameName = (a: string, b: string): boolean => !!key(a) && key(a) === key(b);
