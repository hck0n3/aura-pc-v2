<script lang="ts">
	// The album's own facts, in its header. Only what is known gets a line.
	import * as api from '$lib/api';
	import type { AlbumPage, SongItem } from '$lib/api';
	import { downloads } from '$lib/downloads.svelte';
	import { currentLocale, t } from '$lib/i18n.svelte';
	import { isLiked } from '$lib/player.svelte';
	import { listened, tagOf } from '$lib/stats';
	import FactsCard from './FactsCard.svelte';

	let {
		id,
		album,
		genre,
		released
	}: {
		id: string;
		album: AlbumPage;
		genre?: string;
		/** `YYYY-MM-DD`. */
		released?: string | null;
	} = $props();

	const seconds = (s: SongItem) =>
		/^[\d:]+$/.test(s.duration ?? '')
			? s.duration!.split(':').reduce((sum, part) => sum * 60 + Number(part), 0)
			: 0;
	const length = $derived(album.items.reduce((sum, s) => sum + seconds(s), 0));
	const date = $derived.by(() => {
		// Midday, so no time zone moves the day.
		const at = released ? new Date(`${released}T12:00:00`) : null;
		return at && !Number.isNaN(at.getTime())
			? new Intl.DateTimeFormat(tagOf(currentLocale.id), { dateStyle: 'long' }).format(at)
			: album.items.find((i) => i.year)?.year;
	});
	const online = $derived(!api.isLocalId(id));
	const part = (count: number) => t('album_info.of', { count, total: album.items.length });
	const facts = $derived([
			{ label: t('album_info.released'), value: date },
			{ label: t('columns.genre'), value: genre },
			{ label: t('album_info.tracks'), value: album.continuation ? '' : String(album.items.length) },
			{
				label: t('album_info.length'),
				value: album.continuation || !length ? '' : listened(length, tagOf(currentLocale.id))
			},
			{ label: t('album_info.favourites'), value: online ? part(album.items.filter(isLiked).length) : '' },
			{
				label: t('album_info.downloaded'),
				value: online
					? part(
							album.items.filter((s) => downloads.any(s.video_id)?.status === 'done').length
						)
					: ''
			}
	]);
</script>

<FactsCard title={t('album_info.about')} {facts} />
