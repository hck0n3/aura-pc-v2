// The rules of a list that fills itself, read out as a sentence: "Songs of Salsa in FLAC that I like".
import type { AutoDone, AutoRule } from './api';
import type { TranslationKey } from './i18n.svelte';

type Say = (key: TranslationKey, vars?: Record<string, string>) => string;
export type AutoKind = AutoRule['by'];

export const KINDS: AutoKind[] = ['genre', 'artist', 'sound', 'done', 'years', 'added'];
export const DONE: AutoDone[] = ['liked', 'often', 'never', 'lately', 'forgotten'];
export const DAYS = [7, 30, 90, 365];

/** One word of the sentence to choose: `rule` is what was chosen, or nothing for "any". */
export interface Slot {
	kind: AutoKind;
	rule: AutoRule | null;
}

/** The words a new list starts with. */
export const START: AutoKind[] = ['genre', 'sound', 'done', 'years'];

/** The rules back as words, with the ones every sentence starts with. */
export function slotsOf(rules: AutoRule[]): Slot[] {
	const slots: Slot[] = rules.map((rule) => ({ kind: rule.by, rule }));
	for (const kind of START) if (!rules.some((r) => r.by === kind)) slots.push({ kind, rule: null });
	return inOrder(slots);
}
/** Those of a kind together, however they were added. */
export const inOrder = (slots: Slot[]): Slot[] =>
	KINDS.flatMap((kind) => slots.filter((s) => s.kind === kind));
/** Each once: the same thing picked in two words is one rule. */
export const rulesOf = (slots: Slot[]): AutoRule[] => {
	const all = slots.flatMap((s) => s.rule ?? []);
	const said = all.map((r) => JSON.stringify(r));
	return all.filter((_, i) => said.indexOf(said[i]) === i);
};

export function ruleName(rule: AutoRule, t: Say): string {
	switch (rule.by) {
		case 'genre':
		case 'artist':
			return rule.name || rule.id;
		case 'sound':
			return rule.is === 'hires' ? 'Hi-Res' : rule.is === 'lossless' ? t('own.auto.lossless') : rule.is;
		case 'years': {
			const { from, to } = rule;
			if (from === to) return String(from);
			if (from % 10 || to !== from + 9) return `${from} – ${to}`;
			return t('own.auto.decade', { decade: from < 2000 ? String(from).slice(2) : String(from) });
		}
		case 'added':
			return t(`own.auto.days_${rule.days}` as TranslationKey);
		case 'done':
			return t(`own.auto.${rule.what}`);
	}
}

/** What joins word `i` to the one before it. */
export function joint(slots: Slot[], i: number, t: Say): string {
	const { kind } = slots[i];
	if (i && slots[i - 1].kind === kind) return kind === 'done' ? t('own.auto.and') : t('own.auto.or');
	return t(`own.auto.in_${kind}`);
}

/** The name a list has until it is given one: "Salsa en FLAC". */
export function autoName(slots: Slot[], t: Say): string {
	const chosen = slots.filter((s) => s.rule);
	const words = chosen.map((s, i) => {
		const word = ruleName(s.rule!, t);
		// "Salsa…", but "Songs that I like".
		if (!i) return s.kind === 'done' || s.kind === 'added' ? [t('own.auto.songs'), joint(chosen, i, t), word].join(' ') : word;
		return `${joint(chosen, i, t)} ${word}`;
	});
	const name = words.join(' ');
	return name.charAt(0).toLocaleUpperCase() + name.slice(1);
}
