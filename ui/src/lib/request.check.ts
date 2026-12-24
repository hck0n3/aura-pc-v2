// Self-check for the "Ask for music" screen rules in `request.ts`. Run by `pnpm test`.
import type { MusicFound } from './api';
import { askAgain, chipFixed, ideas, refinements } from './request.ts';

const found = {
	typed: 'rock',
	said: 'rock ',
	chip: 'all',
	fixedFocus: false,
	offersMood: true
} as MusicFound;

const same = (a: unknown, b: unknown, what: string) => {
	const [x, y] = [JSON.stringify(a), JSON.stringify(b)];
	if (x !== y) throw new Error(`${what}: ${x} is not ${y}`);
};

const shown = ideas('Queen', 9, () => 0.99).map((i) => i.key);
same(shown.slice(0, 2), ['request.suggestion_like_artist', 'request.suggestion_morning'], 'first');
same(new Set(shown).size, 8, 'no idea twice');
same(ideas(undefined, 3)[0].key, 'request.suggestion_night', 'late at night');

same(refinements(found, 'Queen').length, 5, 'every refinement');
same(refinements({ ...found, offersMood: false }, undefined).length, 2, 'without a mood');

same(askAgain(found, 'discover', 'rock'), 'rock', 'the request on screen');
same(askAgain(found, 'discover', ''), 'rock', 'an empty field');
same(askAgain(found, 'all', 'rock'), undefined, 'the same filter');
same(askAgain(found, 'discover', 'salsa'), undefined, 'another request being typed');
same(askAgain(null, 'discover', ''), undefined, 'no request');
const fixed = { ...found, fixedFocus: true };
same(askAgain(fixed, 'discover', ''), undefined, 'words that choose the filter');
same([fixed, found].map((f) => chipFixed(f, 'rock')), [true, false], 'whose filter is fixed');
same(chipFixed(fixed, 'salsa'), false, 'a new request frees the filter');
console.log('ok');
