// Self-check for `steering.ts`: what the queue says it follows. Plain node, like the other checks:
//
//     node --experimental-strip-types ui/src/lib/steering.check.ts
//
import type { QueueChip, QueueFollow } from './api';
import { chipsWith, followed } from './steering.ts';

function same(got: unknown, want: unknown, what: string): void {
	const [a, b] = [JSON.stringify(got), JSON.stringify(want)];
	if (a !== b) throw new Error(`FAIL: ${what}: ${a}, not ${b}`);
}

const styles = [
	{ id: 'bachata', name: 'Bachata' },
	{ id: 'salsa', name: 'Salsa' }
];
const said = (over: Partial<QueueFollow>) =>
	followed(
		{
			detected: ['salsa'],
			styles: ['salsa'],
			christian: false,
			language: null,
			override: null,
			fence: 'style',
			...over
		},
		styles,
		(key) => key.split('.').pop()!
	);

same(said({ styles: ['salsa', 'bachata'] }), 'Salsa + Bachata', 'every style by name');
same(said({ christian: true }), 'Salsa · christian', 'the faith after the style');
same(said({ styles: [] }), 'detecting', 'an unknown style is still said');
same(said({ fence: 'family', christian: true }), 'similar · christian', 'the style ran out');
same(said({ fence: 'none' }), 'any', 'nothing holds the queue');
same(said({ override: { kind: 'similar' }, christian: true }), 'similar', 'the listener first');
same(said({ override: { kind: 'any_style' }, fence: 'family' }), 'any', 'over the fence too');

const related: QueueChip = { kind: 'related', label: '', radio: null };
const adele: QueueChip = { kind: 'artist', label: 'Adele', radio: 'RDEMa' };
const mix: QueueChip = { kind: 'mix', label: 'Mix', radio: 'RDb' };
same(chipsWith([related, mix], adele), [related, adele, mix], 'the radio the queue is on stays');
same(chipsWith([related, mix], mix), [related, mix], 'and is not said twice');
same(chipsWith([], adele), [], 'nothing offered');
console.log('ok');
