// Self-check for the samples handed to the recognizer (`microphone.ts`), run by `pnpm test`:
//
//     node --experimental-strip-types ui/src/lib/microphone.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant.
import { encode } from './microphone.ts';

function eq<T>(got: T, want: T, what: string): void {
	const [g, w] = [JSON.stringify(got), JSON.stringify(want)];
	if (g !== w) throw new Error(`FAIL: ${what}: got ${g}, want ${w}`);
}

function samples(b64: string): number[] {
	const raw = atob(b64);
	const view = new DataView(Uint8Array.from(raw, (c) => c.charCodeAt(0)).buffer);
	return Array.from({ length: raw.length / 2 }, (_, i) => view.getInt16(i * 2, true));
}

eq(
	samples(encode(new Float32Array([0, 0.5, 1, -1, 2, -2]))),
	[0, 16384, 32767, -32767, 32767, -32767],
	'full scale at one, and anything louder clipped instead of wrapped round'
);
eq(
	samples(encode(new Float32Array(192_000).fill(0.25))).length,
	192_000,
	'twelve seconds, longer than one fromCharCode call takes'
);

console.log('ok');
