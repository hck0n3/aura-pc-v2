// Plays sorted into days, each under the name a person gives it: today, yesterday, a date.
import type { HistoryGroup, SongItem } from './api';

export function byDay(
	log: { playedAt: number; song: SongItem }[],
	locale: string,
	now = new Date()
): HistoryGroup[] {
	const tag = locale.replace('_', '-');
	const near = new Intl.RelativeTimeFormat(tag, { numeric: 'auto' });
	const start = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
	const name = (d: Date): string => {
		const ago = Math.round((start(now) - start(d)) / 864e5);
		const text =
			ago === 0 || ago === 1
				? near.format(-ago, 'day')
				: d.toLocaleDateString(tag, {
						weekday: 'long',
						day: 'numeric',
						month: 'long',
						year: d.getFullYear() === now.getFullYear() ? undefined : 'numeric'
					});
		return text.charAt(0).toLocaleUpperCase(tag) + text.slice(1);
	};
	const groups: HistoryGroup[] = [];
	let day: number | undefined;
	for (const { playedAt, song } of log) {
		const at = new Date(playedAt * 1000);
		if (start(at) !== day) {
			day = start(at);
			groups.push({ title: name(at), items: [] });
		}
		groups.at(-1)!.items.push(song);
	}
	return groups;
}
