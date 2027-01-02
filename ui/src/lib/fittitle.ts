// How big a title is drawn so that all of it shows: the longer it is, the smaller and the more
// lines, never an ellipsis. Pure, so `fittitle.check.ts` runs it; `fittitle.svelte.ts` measures and
// applies it. Widths are in pixels at the title's full size, so scaling the text by `k` is the same
// as wrapping it in a box `1 / k` times as wide.

/** One unbreakable run of a title, and the space before it (0 where a break needs none). */
export interface Piece {
	width: number;
	gap: number;
}

// A break is allowed around each of these: Chinese, Japanese and Korean, and the scripts that write
// no spaces between words (Thai, Lao, Khmer, Burmese). A hyphen allows one after it.
const PIECES =
	/[\u0e00-\u0eff\u1000-\u109f\u1780-\u17ff\u3000-\u9fff\uac00-\ud7af\uf900-\ufaff\uff00-\uffef]|[^\s\u0e00-\u0eff\u1000-\u109f\u1780-\u17ff\u3000-\u9fff\uac00-\ud7af\uf900-\ufaff\uff00-\uffef-]*-+|[^\s\u0e00-\u0eff\u1000-\u109f\u1780-\u17ff\u3000-\u9fff\uac00-\ud7af\uf900-\ufaff\uff00-\uffef-]+/g;

export function pieces(text: string, measure: (s: string) => number): Piece[] {
	const out: Piece[] = [];
	let at = 0;
	for (const m of text.matchAll(PIECES)) {
		const spaced = m.index > at;
		out.push({ width: measure(m[0]), gap: spaced && out.length ? measure(' ') : 0 });
		at = m.index + m[0].length;
	}
	return out;
}

/** Lines `list` takes in `width`. A piece wider than that makes it Infinity, or with `split` goes
 *  on over as many lines as it needs. */
export function linesIn(list: Piece[], width: number, split = false): number {
	let lines = 1;
	let x = 0;
	for (const p of list) {
		if (p.width > width) {
			if (!split) return Infinity;
			const over = Math.ceil(p.width / width);
			lines += over - (x ? 0 : 1);
			x = p.width - (over - 1) * width;
		} else if (x && x + p.gap + p.width > width) {
			lines++;
			x = p.width;
		} else x += (x ? p.gap : 0) + p.width;
	}
	return lines;
}

/**
 * The size of a big title, as a fraction of its full one: the largest that keeps it within the
 * height of `room` full-size lines. Under `min` it stops shrinking and takes the lines it needs.
 */
export function bigScale(list: Piece[], width: number, min: number, room = 2): number {
	for (let k = 1; k > min; k *= 0.98) if (linesIn(list, width / k) * k <= room) return k;
	return Math.min(1, min);
}

/**
 * The size of a card's title, px, and its lines. `size` is its full one and `room` the lines the
 * design gives it. The card may grow, so a small title takes another line before it gets hard to
 * read; a heading gets smaller first, like the player's.
 */
export function cardFit(list: Piece[], width: number, size: number, room: number) {
	if (size >= 20) {
		const k = bigScale(list, width, Math.max(15 / size, 0.45), room);
		return { size: size * k, lines: linesIn(list, width / k, true) };
	}
	const steps = [
		[1, room],
		[0.93, room],
		[0.93, room + 1],
		[0.86, room + 1]
	];
	for (const [k, lines] of steps) {
		const got = linesIn(list, width / k);
		if (got <= lines) return { size: size * k, lines: got };
	}
	// More lines from here on. A long word is only split when it would not fit a size smaller either.
	for (const k of [0.86, 0.78]) {
		const lines = linesIn(list, width / k);
		if (lines < Infinity) return { size: size * k, lines };
	}
	return { size: size * 0.86, lines: linesIn(list, width / 0.86, true) };
}

/** A title's size in a list row, px at the default text size. */
export interface RowFit {
	size: number;
	lines: number;
	/** Of one line. */
	height: number;
}
/** What a row's title is set at when it fits. */
export const ROW: RowFit = { size: 14, lines: 1, height: 20 };
// The row keeps its height, so the lines share what its padding leaves.
const ROW_FITS: RowFit[] = [
	ROW,
	{ size: 13, lines: 1, height: 20 },
	{ size: 13, lines: 2, height: 16 },
	{ size: 12, lines: 2, height: 15 },
	{ size: 11, lines: 3, height: 12 },
	{ size: 10, lines: 3, height: 12 },
	{ size: 9, lines: 4, height: 9.5 }
];

/** The largest that holds the whole title. A word is only split under 11px. */
export function rowFit(list: Piece[], width: number): RowFit {
	for (const f of ROW_FITS) {
		const lines = linesIn(list, (width * ROW.size) / f.size, f.size < 11);
		if (lines <= f.lines) return { ...f, lines };
	}
	return { size: 8, lines: linesIn(list, (width * ROW.size) / 8, true), height: 8 };
}
