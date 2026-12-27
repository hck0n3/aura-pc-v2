// Self-check for how two spellings of an artist's name are compared (`namekey.ts`):
//
//     node --experimental-strip-types ui/src/lib/namekey.check.ts
import { nameKey } from './namekey.ts';

function same(a: string, b: string, want: boolean): void {
	if ((nameKey(a) === nameKey(b)) !== want) throw new Error(`${a} / ${b}`);
}

same('Álex  Zurdo', 'alex zurdo', true);
same('T.O.B.B', 't o b b', true);
same('Alex Campos & Angie Rose', 'Alex Campos', false);
same('Би-2', '2', false);
same('!!!', '', false);
console.log('ok');
