// Self-check, run with:
//     node --experimental-strip-types ui/src/lib/songlinks.check.ts
import { linked, sameName } from './songlinks.ts';

const ok = (cond: boolean, what: string) => {
	if (!cond) throw new Error(what);
};

ok(linked(undefined) === undefined, 'no line');
ok(linked([{ text: 'Marcos Witt' }]) === undefined, 'names with no page are not links');
const runs = [{ text: 'Redimi2', id: 'UC1' }, { text: ' y ' }, { text: 'Ander Bock' }];
ok(linked(runs) === runs, 'one link is enough');
ok(sameName('Marcos Witt', ' marcos witt'), 'same name');
ok(sameName('José José', 'Jose Jose'), 'same name');
ok(!sameName('Marcos Witt', 'Marcos'), 'same name');
ok(!sameName('', ''), 'same name');
console.log('ok');
