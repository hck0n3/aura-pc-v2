// Self-check for `smarthome.ts`:
//
//     node --experimental-strip-types ui/src/lib/smarthome.check.ts
import { blockOf, countryOf, isSmartKey, rotate, SMART_BLOCKS } from './smarthome.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}

const keys = ['@picks', '@mixes', '@seasonal', '@day_mix', '@podcasts', '@weekly', '@forgotten', 'x'];
const blocks = keys.map((key) => ({ key }));
const orders = Array.from({ length: 14 }, (_, day) => rotate(blocks, 20_000 + day).map((b) => b.key));

for (const order of orders) {
	ok([...order].sort().join() === [...keys].sort().join(), 'nothing is lost or repeated');
	ok(order[0] === '@picks' && order.at(-1) === 'x', 'what is not free keeps its place');
	ok(order.indexOf('@seasonal') === order.indexOf('@mixes') + 1, 'the season follows the mixes');
}
ok(new Set(orders.map((o) => o.join())).size > 3, 'the order changes with the days');
ok(rotate(blocks, 7).join() === rotate(blocks, 7).join(), 'and not within one');
ok(rotate([{ key: '@seasonal' }], 1).length === 1, 'a season without mixes stays');

ok(blockOf({ id: 'daily_mix', items: [] }) === '@mixes', 'the mixes share a block');
ok(blockOf({ id: 'part_mix', items: [] }) === '@day_mix', 'by the hour or by the day, one block');
ok(isSmartKey(blockOf({ id: 'weekly', items: [] })), 'a shelf has a block');
ok(!isSmartKey('@picks') && !isSmartKey('toString'), 'and others are not ours');
ok(Object.keys(SMART_BLOCKS).length === 10, 'every block has a group');

ok(countryOf('es-HN') === 'HN' && countryOf('zh-Hant-TW') === 'TW', 'the region of a language');
ok(countryOf('es') === undefined && countryOf('es-419') === undefined, 'none when it has none');
