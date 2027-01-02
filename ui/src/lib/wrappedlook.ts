// How the year's story looks: Aura for Android's giant type on flat strong colours
// (`AuraWrappedStories.kt`). The screen and the picture to share both read it from here.
// Pure: `wrappedlook.check.ts` pins it.

export interface Swatch {
	ground: string;
	ink: string;
	/** The one highlight: the figure, the bar that stands out. It reads on the ground too. */
	pop: string;
}

const BLACK = '#111111';
const WHITE = '#ffffff';

/** One after another, a card each: violet, coral, yellow, lime, blue, pink, mint and black. */
export const SWATCHES: Swatch[] = [
	{ ground: '#5b2cff', ink: WHITE, pop: '#ffe14d' },
	{ ground: '#ff4d2e', ink: BLACK, pop: WHITE },
	{ ground: '#ffd23f', ink: BLACK, pop: '#5b2cff' },
	{ ground: '#c6f25a', ink: BLACK, pop: '#5b2cff' },
	{ ground: '#2d46b9', ink: WHITE, pop: '#c6f25a' },
	{ ground: '#ff7ab6', ink: BLACK, pop: '#2d2db9' },
	{ ground: '#2fe0c5', ink: BLACK, pop: '#5b2cff' },
	{ ground: '#141414', ink: WHITE, pop: '#ffd23f' }
];
export const swatch = (i: number): Swatch => SWATCHES[i % SWATCHES.length];

export const GIANT_WEIGHT = 900;
/** In ems, on both: tight as a poster sets it. */
export const GIANT_SPACING = -0.045;
export const GIANT_LEADING = 0.94;

/** `text` broken into lines no wider than `room`. A word wider than that has its line alone. */
export function wrapText(text: string, room: number, width: (s: string) => number): string[] {
	const lines: string[] = [];
	let line = '';
	for (const word of text.trim().split(/\s+/)) {
		const longer = line ? `${line} ${word}` : word;
		if (line && width(longer) > room) {
			lines.push(line);
			line = word;
		} else line = longer;
	}
	return line ? [...lines, line] : lines;
}

/** The largest size, from `min` to `max`, at which `text` takes at most `lines` lines and none runs
 *  over `room`. `width`: how wide a string is at size 100. At `min` it may still run over. */
export function fitText(
	text: string,
	room: number,
	width: (s: string) => number,
	{ max, min = 24, lines = 2 }: { max: number; min?: number; lines?: number }
): { size: number; lines: string[] } {
	const at = (size: number) => wrapText(text, (room * 100) / size, width);
	const fits = (size: number) => {
		const set = at(size);
		return set.length <= lines && set.every((l) => (width(l) * size) / 100 <= room);
	};
	let [low, high] = [min, Math.max(min, Math.floor(max))];
	while (low < high) {
		const mid = Math.ceil((low + high) / 2);
		if (fits(mid)) low = mid;
		else high = mid - 1;
	}
	return { size: low, lines: at(low) };
}
