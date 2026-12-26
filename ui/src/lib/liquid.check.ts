// Self-check for the lens of the floating panes. Run it: pnpm test
import { push } from './liquid.ts';

const ok = (cond: boolean, what: string) => {
	if (!cond) throw new Error(what);
};
const at = (x: number, y: number) => push(x, y, 300, 200, 26, 32);
const flat = (p: number[]) => p.every((v) => Math.abs(v) < 1e-9);

ok(flat(at(150, 100)), 'the middle is flat');
ok(flat(at(40, 100)), 'nothing bends further in than the rim');
ok(at(0, 100)[0] > 0.99 && at(0, 100)[1] === 0, 'the left edge looks inwards, to the right');
ok(at(300, 100)[0] < -0.99, 'the right edge looks inwards, to the left');
ok(at(150, 0)[1] > 0.99 && at(150, 200)[1] < -0.99, 'so do the top and the bottom');
ok(at(2, 100)[0] > at(10, 100)[0] && at(10, 100)[0] > at(25, 100)[0], 'it eases off inwards');
const [cx, cy] = at(8, 8);
ok(cx > 0 && Math.abs(cx - cy) < 1e-9, 'a corner bends along its diagonal');
ok([...at(0, 0), ...at(-5, 100)].every(Number.isFinite), 'outside the corner is still a number');

console.log('liquid.check: ok');
