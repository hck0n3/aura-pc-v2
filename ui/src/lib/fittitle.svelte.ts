// Titles that show whole, whatever their length (`fittitle.ts` says how). `{@attach}` one of these
// to the element holding the text; its parent sets the full size. The words are measured on a
// canvas and the box by a ResizeObserver, which reports after layout, so neither asks the page for
// one (docs/UI-PERFORMANCE.md): a list pays one write per long title, and nothing for the others.
import { bigScale, cardFit, pieces, ROW, rowFit, type Piece } from './fittitle';

interface Fit {
	text: string;
	node: HTMLElement;
	/** Of the list row, or null for a big title. */
	row: HTMLElement | null;
	width: number;
	/** A card's title: the lines it is given. */
	card?: number;
	/** The cell of a `.card-grid` it is in: it watches that, and gives it the height it needs. */
	cell?: HTMLElement | null;
}

// The canvas and the page round a word differently, and by more at another size of the same font.
const SLACK = 0.97;
/** The smallest a big title gets, px. */
const MIN_BIG = 16;
/** A `.card-grid` card (layout.css): its own height, its title's line and its side paddings, px. */
const CELL = { height: 204, line: 20, padding: 16 };

const fits = new Map<Element, Set<Fit>>();
let observer: ResizeObserver | undefined;
let canvas: CanvasRenderingContext2D | null | undefined;
let widths = new Map<string, number>();

function measured(fit: Fit): { list: Piece[]; size: number; spacing: number } {
	const css = getComputedStyle(fit.card ? fit.node : fit.node.parentElement!);
	const size = parseFloat(css.fontSize);
	const spacing = parseFloat(css.letterSpacing) || 0;
	const font = `${css.fontWeight} ${size}px ${css.fontFamily}`;
	canvas ??= document.createElement('canvas').getContext('2d');
	if (canvas && canvas.font !== font) canvas.font = font;
	const list = pieces(fit.text, (s) => {
		const key = `${font}\n${s}`;
		let w = widths.get(key);
		if (w === undefined) {
			w = canvas?.measureText(s).width ?? s.length * size * 0.6;
			if (widths.size > 5000) widths = new Map();
			widths.set(key, w);
		}
		return w + s.length * spacing;
	});
	return { list, size, spacing };
}

/** All the reads first, then all the writes: a write between two reads costs a style pass each. */
function apply(todo: Fit[]) {
	// A card's title sets its full size itself, so what an earlier fit wrote there goes first.
	for (const { card, node } of todo) if (card && node.style.fontSize) node.style.fontSize = '';
	const writes = todo.map((fit) => {
		const { list, size, spacing } = measured(fit);
		const width = (fit.width - (fit.cell ? CELL.padding : 0)) * SLACK;
		if (fit.card) {
			const f = cardFit(list, width, size, fit.card);
			const { style } = fit.node;
			return () => {
				style.fontSize = f.size === size ? '' : `${f.size / 16}rem`;
				style.lineHeight = f.lines > 1 && size < 20 ? '1.25' : '';
				if (!fit.cell) return;
				const extra = f.lines > 1 ? Math.ceil(f.lines * f.size * 1.25) - CELL.line : 0;
				fit.cell.style.minHeight = extra > 0 ? `${(CELL.height + extra) / 16}rem` : '';
			};
		}
		if (fit.row) {
			const f = rowFit(list, width);
			return () => {
				const { style } = fit.node;
				style.fontSize = f.size === ROW.size ? '' : `${f.size / ROW.size}em`;
				style.whiteSpace = f.lines === 1 ? 'nowrap' : 'normal';
				style.lineHeight = f.lines === 1 ? '' : `${f.height / 16}rem`;
				// The row keeps its height: the extra lines go into its padding.
				const extra = f.lines === 1 ? 0 : f.lines * f.height - ROW.height;
				fit.row!.style.marginBlock = extra ? `${-extra / 32}rem` : '';
			};
		}
		const k = bigScale(list, width, MIN_BIG / size);
		return () => {
			fit.node.style.fontSize = `${k}em`;
			fit.node.style.letterSpacing = `${spacing / size}em`;
		};
	});
	for (const write of writes) write();
}

function watch(box: Element, fit: Fit) {
	if (!observer) {
		observer = new ResizeObserver((entries) => {
			const todo: Fit[] = [];
			for (const e of entries)
				for (const f of fits.get(e.target) ?? []) {
					// Only the width counts: the height is what this changes.
					if (!e.contentRect.width || Math.abs(e.contentRect.width - f.width) < 0.5) continue;
					f.width = e.contentRect.width;
					todo.push(f);
				}
			apply(todo);
		});
		// A theme's font can land after the first titles were measured with its stand-in.
		document.fonts?.addEventListener('loadingdone', () => {
			widths = new Map();
			apply([...fits.values()].flatMap((s) => [...s]).filter((f) => f.width));
		});
	}
	fits.set(box, (fits.get(box) ?? new Set()).add(fit));
	observer.observe(box);
	return () => {
		const set = fits.get(box);
		set?.delete(fit);
		if (!set?.size) {
			fits.delete(box);
			observer!.unobserve(box);
		}
	};
}

/** The title of a list row: `node` fills the width there is, inside a `[data-title-box]`. */
export const fitRow = (text: string) => (node: HTMLElement) =>
	watch(node, { text, node, row: node.closest<HTMLElement>('[data-title-box]')!, width: 0 });

/** The name on a card, a tile or a page's heading, in the `lines` the design gives it. The element
 *  has to be as wide as the room it has, not as its text: a block, or `flex-1`.
 *
 *  In a `.card-grid` the cell is watched instead. An off-screen card's inside is skipped, so its
 *  title would only be measured on the way in, and the grid would grow under the scroll. The cell
 *  always has its width, so every card has its final height before the first paint. */
export const fitName =
	(text: string, lines = 1) =>
	(node: HTMLElement) => {
		const cell = node.closest<HTMLElement>('.card-grid > *');
		const off = watch(cell ?? node, { text, node, row: null, width: 0, card: lines, cell });
		return () => {
			off();
			if (cell) cell.style.minHeight = '';
			node.style.fontSize = node.style.lineHeight = '';
		};
	};

/** The big title of a player: within the height of two full-size lines, in the `[data-fit-box]`
 *  around it, or in its own box when there is none. */
export const fitBig = (text: string) => (node: HTMLElement) =>
	watch(node.closest('[data-fit-box]') ?? node, { text, node, row: null, width: 0 });
