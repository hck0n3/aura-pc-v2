// What the queue follows, in words. The rules live in Rust (smart_queue/steer.rs).

import type { QueueChip, QueueFollow } from './api';
import type { TranslationKey } from './i18n.svelte';

type T = (key: TranslationKey) => string;

/** The names of these styles, as «Salsa + Bachata». */
export const styleNames = (ids: string[], styles: { id: string; name: string }[]) =>
	ids.map((id) => styles.find((s) => s.id === id)?.name ?? id).join(' + ');

/** What the queue is held to now: what the listener said, or else what the last songs met. */
export function followed(
	follow: QueueFollow,
	styles: { id: string; name: string }[],
	t: T
): string {
	if (follow.override?.kind === 'any_style') return t('hidden.steer.any');
	if (follow.override?.kind === 'similar') return t('hidden.steer.similar');
	const style =
		follow.fence === 'family'
			? t('hidden.steer.similar')
			: follow.fence === 'none'
				? t('hidden.steer.any')
				: styleNames(follow.styles, styles) || t('hidden.steer.detecting');
	return follow.christian ? `${style} · ${t('hidden.steer.christian')}` : style;
}

export const sameChip = (a: QueueChip, b: QueueChip) => a.kind === b.kind && a.radio === b.radio;

/** The radios offered, always with the one the queue is on: the next song may not offer it. */
export function chipsWith(offered: QueueChip[], on: QueueChip | undefined): QueueChip[] {
	if (!on || !offered.length || offered.some((c) => sameChip(c, on))) return offered;
	return [offered[0], on, ...offered.slice(1)];
}
