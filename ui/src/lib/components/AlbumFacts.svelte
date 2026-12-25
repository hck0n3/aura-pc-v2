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
		items,
		genre,
		released
	}: {
		id: string;
		album: AlbumPage;
		/** The rows on screen: with no connection, a local album is only what is on this computer. */
		items: SongItem[];
		genre?: string;
		/** `YYYY-MM-DD`. */
		released?: string | null;
	} = $props();

	const seconds = (s: SongItem) =>
		/^[\d:]+$/.test(s.duration ?? '')
			? s.duration!.split(':').reduce((sum, part) => sum * 60 + Number(part), 0)
			: 0;
	const length = $derived(items.reduce((sum, s) => sum + seconds(s), 0));
	const date = $derived.by(() => {
		// Midday, so no time zone moves the day.
		const at = released ? new Date(`${released}T12:00:00`) : null;
		return at && !Number.isNaN(at.getTime())
			? new Intl.DateTimeFormat(tagOf(currentLocale.id), { dateStyle: 'long' }).format(at)
			: items.find((i) => i.year)?.year;
	});
	const online = $derived(!api.isLocalId(id) || !!album.webId);
	const local = $derived(api.isLocalId(id) && !!album.own);
	/** Every song of theirs on this computer: no record with a date. */
	const artist = $derived(id.startsWith(api.LOCAL_ARTIST_PREFIX));
	const own = $derived(new Set(album.own));
	const part = (count: number) => t('album_info.of', { count, total: items.length });
	const here = $derived.by(() => {
		if (artist || !(local || online)) return '';
		const saved = (s: SongItem) => downloads.any(s.video_id)?.status === 'done';
		return part(items.filter((s) => (local ? own.has(s.video_id) : saved(s))).length);
	});
	const facts = $derived([
			{ label: t('album_info.released'), value: artist ? '' : date },
			{ label: t('columns.genre'), value: genre },
			{ label: t('album_info.tracks'), value: album.continuation ? '' : String(items.length) },
			{
				label: t('album_info.length'),
				value: album.continuation || !length ? '' : listened(length, tagOf(currentLocale.id))
			},
			{ label: t('album_info.favourites'), value: online ? part(items.filter(isLiked).length) : '' },
			{
				label: local ? t('local.on_this_computer') : t('album_info.downloaded'),
				value: here
			}
	]);
</script>

<FactsCard title={t(artist ? 'album_info.artist' : 'album_info.about')} {facts} />
