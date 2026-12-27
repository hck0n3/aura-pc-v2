// @ts-nocheck: Node, which the app never sees, and no types for it here.
// Run with:
//     node --experimental-strip-types ui/src/lib/autolist.check.ts
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import type { AutoRule } from './api.ts';
import { autoName, inOrder, joint, ruleName, rulesOf, slotsOf } from './autolist.ts';

const words = JSON.parse(readFileSync(new URL('./locales/es.json', import.meta.url), 'utf8'));
const t = (key: string, vars: Record<string, string> = {}) => {
	const text = key.split('.').reduce((at, k) => at?.[k], words) as string;
	assert.equal(typeof text, 'string', key);
	return text.replace(/\{(\w+)\}/g, (_, v) => vars[v]);
};
const salsa: AutoRule = { by: 'genre', id: 'salsa', name: 'Salsa' };
const flac: AutoRule = { by: 'sound', is: 'FLAC' };
const liked: AutoRule = { by: 'done', what: 'liked' };

const slots = slotsOf([flac, salsa]);
assert.deepEqual(slots.map((s) => s.kind), ['genre', 'sound', 'done', 'years']);
assert.equal(autoName(slots, t), 'Salsa en FLAC');
assert.equal(autoName(slotsOf([]), t), '');
assert.equal(autoName(slotsOf([liked]), t), 'Canciones que me gustan');
assert.deepEqual(rulesOf(slots), [salsa, flac]);
assert.deepEqual(rulesOf([...slots, { kind: 'genre', rule: { ...salsa } }]), [salsa, flac]);

const two = inOrder([...slots, { kind: 'genre', rule: { by: 'genre', id: 'pop', name: 'Pop' } }]);
assert.equal(joint(two, 1, t), 'o');
assert.equal(autoName(two, t), 'Salsa o Pop en FLAC');

const years = (from: number, to: number) => ruleName({ by: 'years', from, to }, t);
assert.equal(years(1990, 1999), 'los años 90');
assert.equal(years(2010, 2019), 'los años 2010');
assert.equal(years(2022, 2022), '2022');
for (const days of [7, 30, 90, 365]) assert.ok(ruleName({ by: 'added', days }, t));
for (const what of ['liked', 'often', 'never', 'lately', 'forgotten'] as const)
	assert.ok(ruleName({ by: 'done', what }, t));
console.log('autolist ok');
