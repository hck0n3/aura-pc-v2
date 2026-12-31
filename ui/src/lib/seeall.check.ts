// Self-check for `seeall.ts`:
//
//     node --experimental-strip-types ui/src/lib/seeall.check.ts
import type { BrowseItem } from './api';
import { openedFrom, some, withShelf } from './seeall.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}
const card = (id: string): BrowseItem => ({ kind: 'album', id, title: id });
const ids = (list: BrowseItem[]) => list.map((i) => i.id).join();

const list = [card('b'), card('c')];
ok(withShelf(list, 'UC1', 'albums') === list, 'opened with no shelf, it is the list');
openedFrom('UC1', 'albums', [card('a'), card('b')]);
ok(ids(withShelf(list, 'UC1', 'albums')) === 'a,b,c', 'what the shelf shows is there, once');
ok(ids(withShelf([], 'UC1', 'albums')) === 'a,b', 'never empty when the shelf was not');
ok(withShelf(list, 'UC1', 'singles') === list, 'albums and singles share an id, not a shelf');
ok(some([]) === null && some(null) === null && some(list) === list, 'an empty list is no answer');
console.log('ok');
