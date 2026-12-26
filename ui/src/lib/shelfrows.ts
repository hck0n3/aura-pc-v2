import type { ArtistCarousel } from './api';

/** One shelf of a page, as `Shelves` draws it. */
export interface ShelfRow extends ArtistCarousel {
	onMore?: () => void;
}

/** A shelf this small leaves most of its row empty. */
export const FEW = 4;

const isShort = (s: ShelfRow) => s.items.length <= FEW && s.items.every((i) => i.kind !== 'song');
const fits = (s: ShelfRow) => s.items.every((i) => i.kind !== 'song');

/**
 * Which shelves share a line. A short one takes the next one beside it, in the page's own order; a
 * short one left at the end joins the line above. Songs are columns of rows and keep their own line.
 */
export function shelfRows<T extends ShelfRow>(sections: T[]): T[][] {
	const rows: T[][] = [];
	for (const s of sections) {
		const line = rows.at(-1);
		const beside = line?.length === 1 && isShort(line[0]) && fits(s);
		if (beside) line.push(s);
		else rows.push([s]);
	}
	const [above, last] = rows.slice(-2);
	if (last && last.length === 1 && isShort(last[0]) && above.length === 1 && fits(above[0])) {
		rows.splice(-2, 2, [above[0], last[0]]);
	}
	return rows;
}
