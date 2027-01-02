// "Your taste" in words: puts the facts Rust read from the history (`discover/taste_summary.rs`)
// into sentences, with only the parts there is data for. Pure; `tastesummary.check.ts` runs it.
import type { TasteSummary } from './api';

/** The keys of `discover.taste.summary` this uses. */
type Say = (key: string, params?: Record<string, string | number>) => string;

/** A style in the middle of a sentence: "Pop latino" is "pop latino", but R&B and K-Pop stay. */
export function inSentence(style: string): string {
	const [first, second] = style;
	return second && second === second.toLowerCase() && second !== second.toUpperCase()
		? first.toLowerCase() + style.slice(1)
		: style;
}

/** "a, b y c", as the language says it. */
function list(names: string[], locale: string): string {
	return new Intl.ListFormat(locale, { type: 'conjunction' }).format(names);
}

const sentence = (parts: string[]) => (parts.length ? `${parts.join(' ')}.` : '');

/** The nineties are "90"; from 2000 on, the whole number. */
export const shortDecade = (decade: number): string =>
	decade < 2000 ? String(decade % 100).padStart(2, '0') : String(decade);

/** The first sentence is the headline; the rest is the paragraph under it. */
export function sentences(s: TasteSummary, say: Say, locale: string): string[] {
	const out: string[] = [];
	if (s.focus) out.push(say(s.focus, { styles: list(s.styles.map(inSentence), locale) }));
	const names = s.artists.map((a) => a.name);
	if (names.length)
		out.push(say(names.length > 1 ? 'artists' : 'artist', { artists: list(names, locale) }));
	const [most] = s.artists;
	if (most && most.plays > 1) out.push(say('most', { artist: most.name, count: most.plays }));
	const decade = s.decades.length ? shortDecade(s.decades[0]) : null;
	const when = s.part ? [say(s.part)] : [];
	if (decade) when.push(say(s.part ? 'decade' : 'decade_only', { decade }));
	if (when.length) out.push(sentence(when));
	if (s.newArtist) out.push(say('new', { artist: s.newArtist.name }));
	return out;
}
