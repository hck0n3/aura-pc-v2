// Self-check for `tastesummary.ts`:
//
//     node --experimental-strip-types ui/src/lib/tastesummary.check.ts
import type { TasteSummary } from './api';
import { inSentence, sentences, shortDecade } from './tastesummary.ts';

function eq(got: unknown, want: unknown, what: string): void {
	if (JSON.stringify(got) !== JSON.stringify(want))
		throw new Error(`FAIL: ${what}: ${JSON.stringify(got)}`);
}

const say = (key: string, params: Record<string, string | number> = {}) =>
	[key, ...Object.values(params)].join(':');
const artist = (name: string, plays: number) => ({ id: null, name, plays, thumbnail: null });
const all: TasteSummary = {
	focus: 'two',
	styles: ['Pop latino', 'R&B'],
	artists: [artist('Barak', 42), artist('Queen', 9), artist('Adele', 3)],
	decades: [1990, 2010],
	part: 'night',
	newArtist: artist('Morat', 4),
	plays: 90
};
eq(
	sentences(all, say, 'es'),
	[
		'two:pop latino y R&B',
		'artists:Barak, Queen y Adele',
		'most:Barak:42',
		'night decade:90.',
		'new:Morat'
	],
	'everything known'
);
const bare = { ...all, focus: null, styles: [], artists: [artist('Barak', 1)], newArtist: null };
eq(sentences({ ...bare, part: null }, say, 'es'), ['artist:Barak', 'decade_only:90.'], 'one artist');
eq(sentences({ ...bare, artists: [], part: null, decades: [] }, say, 'es'), [], 'nothing known');
eq(['K-Pop', 'EDM', 'Reguetón', ''].map(inSentence), ['K-Pop', 'EDM', 'reguetón', ''], 'style names');
eq([1980, 2000, 2010].map(shortDecade), ['80', '2000', '2010'], 'decades');
