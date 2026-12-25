// Two things the year's story draws on: the song of the year day by day, and where in a song its
// preview starts. Pure, so `recap.check.ts` can pin the edges.
import { dayKey } from './stats.ts';

const dateOf = (key: string) => {
	const [y, m, d] = key.split('-').map(Number);
	return new Date(y, m - 1, d);
};

/** The longest run of consecutive days in `days` (`[2026-10-17, secs]`, oldest first, only days
 *  with a play), so a streak never reaches outside the year. */
export function longestRun(days: [string, number][]): number {
	let [run, best, last] = [0, 0, null as Date | null];
	for (const [key] of days) {
		const d = dateOf(key);
		// Rounded: a day across a clock change is 23 or 25 hours long.
		run = last && Math.round((d.getTime() - last.getTime()) / 864e5) === 1 ? run + 1 : 1;
		best = Math.max(best, run);
		last = d;
	}
	return best;
}

/** Days with a play the song of the year needs before its slide shows its grid: fewer, and the
 *  grid shows a week's obsession, not a habit. */
export const SONG_DAYS_MIN = 20;

export interface HeatWeek {
	/** Plays per day, Sunday first; `null` outside the range. */
	days: (number | null)[];
	/** The month to name above this column: the one that starts in it. */
	month: Date | null;
}

/** The song of the year's grid, GitHub style: a column per week (Sunday first) from `from` to `to`
 *  (their local days), each cell that day's plays. `days` as Rust sends them, `[2026-10-17, n]`. */
export function heatWeeks(days: [string, number][], from: Date, to: Date): HeatWeek[] {
	const plays = new Map(days);
	const first = new Date(from.getFullYear(), from.getMonth(), from.getDate());
	const last = new Date(to.getFullYear(), to.getMonth(), to.getDate());
	const at = new Date(first.getFullYear(), first.getMonth(), first.getDate() - first.getDay());
	const weeks: HeatWeek[] = [];
	while (at <= last) {
		const week: HeatWeek = { days: [], month: null };
		for (let i = 0; i < 7; i++, at.setDate(at.getDate() + 1)) {
			const inside = at >= first && at <= last;
			week.days.push(inside ? (plays.get(dayKey(at)) ?? 0) : null);
			if (inside && at.getDate() === 1) week.month = new Date(at);
		}
		weeks.push(week);
	}
	// The first column names its month too, unless the next name would sit on top of it.
	if (weeks.length && !weeks[0].month && !weeks.slice(1, 3).some((w) => w.month)) weeks[0].month = first;
	return weeks;
}

/** A song's length ("3:45", "1:02:10") in seconds; 0 when unknown. */
export function lengthOf(duration: string | null | undefined): number {
	const m = /^(?:(\d+):)?(\d+):(\d{2})$/.exec(duration?.trim() ?? '');
	return m ? (Number(m[1] ?? 0) * 60 + Number(m[2])) * 60 + Number(m[3]) : 0;
}

/** Where a slide's song starts: a third of the way in, where a chorus usually is, with at least
 *  45 s left to hear. From the top when the length is unknown. */
export function previewAt(duration: string | null | undefined): number {
	const len = lengthOf(duration);
	return Math.max(0, Math.min(Math.round(len / 3), len - 45));
}
