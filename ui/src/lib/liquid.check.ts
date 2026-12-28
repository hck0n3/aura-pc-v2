// Self-check for the lens of the floating panes. Run it: pnpm test
import { curve, push } from './liquid.ts';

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

// From a button to a window: every point takes its picture from inside the pane, and the curve is
// spent by the middle, so no seam runs along it.
for (const [w, h, r] of [[205, 30, 15], [146, 38, 19], [40, 40, 20], [230, 52, 24], [300, 200, 24]]) {
	const { rim, bend } = curve(w, h);
	for (let y = 0.5; y < h; y++)
		for (let x = 0.5; x < w; x++) {
			const [dx, dy] = push(x, y, w, h, r, rim);
			const [sx, sy] = [x + dx * bend, y + dy * bend];
			ok(sx >= 0 && sx <= w && sy >= 0 && sy <= h, `${w}x${h}: ${x},${y} reads outside the pane`);
		}
	ok(flat(push(w / 2, h / 2, w, h, r, rim)), `${w}x${h}: the middle is flat`);
}

console.log('liquid.check: ok');
