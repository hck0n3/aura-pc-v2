<script lang="ts">
	// The playlist's own facts, in its header. Only what is known gets a line.
	import * as api from '$lib/api';
	import type { SongItem } from '$lib/api';
	import { downloads } from '$lib/downloads.svelte';
	import { currentLocale, t } from '$lib/i18n.svelte';
	import { isLiked } from '$lib/player.svelte';
	import { genreOf } from '$lib/songfacts.svelte';
	import { listened, tagOf } from '$lib/stats';
	import FactsCard from './FactsCard.svelte';

	let {
		id,
		items,
		whole,
		total
	}: {
		id: string;
		items: SongItem[];
		/** Every page is in, so what is counted here is the whole list. */
		whole: boolean;
		/** YouTube's own count, while it isn't. */
		total?: number;
	} = $props();

	const seconds = (s: SongItem) =>
		/^[\d:]+$/.test(s.duration ?? '')
			? s.duration!.split(':').reduce((sum, part) => sum * 60 + Number(part), 0)
			: 0;
	const length = $derived(whole ? items.reduce((sum, s) => sum + seconds(s), 0) : 0);
	/** The two most of its songs have, of those whose genre is known. */
	const genres = $derived.by(() => {
		const count = new Map<string, number>();
		for (const s of items) {
			const g = genreOf(s);
			if (g) count.set(g, (count.get(g) ?? 0) + 1);
		}
		return [...count]
			.sort((a, b) => b[1] - a[1])
			.slice(0, 2)
			.map(([g]) => g)
			.join(', ');
	});
	const part = (count: number) => t('album_info.of', { count, total: items.length });
	const facts = $derived([
			{ label: t('album_info.tracks'), value: whole ? String(items.length) : total ? String(total) : '' },
			{ label: t('album_info.length'), value: length ? listened(length, tagOf(currentLocale.id)) : '' },
			{ label: t('columns.genre'), value: genres },
			{
				label: t('album_info.favourites'),
				value: whole && id !== api.LIKED_MUSIC_ID ? part(items.filter(isLiked).length) : ''
			},
			{
				label: t('album_info.downloaded'),
				value: whole
					? part(items.filter((s) => downloads.any(s.video_id)?.status === 'done').length)
					: ''
			}
	]);
</script>

<FactsCard title={t('playlist_info.about')} {facts} />
