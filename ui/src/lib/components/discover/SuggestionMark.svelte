<script lang="ts">
	// The mark on a queue row the smart mix brought in: what it goes with, and a way to keep it.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { PlusSignIcon, SparklesIcon } from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import { addSongsToPlaylist, library, playback, savedIn, setRating } from '$lib/player.svelte';
	import { t } from '$lib/i18n.svelte';

	let { song }: { song: api.SongItem } = $props();

	const from = $derived(playback.queue.sourceId);
	const liked = $derived(from === api.LIKED_MUSIC_ID);
	// Only a playlist of the user's can take the song. An album can't, nor one saved from someone.
	const target = $derived(
		from && !savedIn.readOnly.includes(from)
			? library.items.find((i) => i.id === from && i.kind === 'playlist')
			: undefined
	);
	const why = $derived(
		song.suggested
			? t('discover.mix.because', { title: song.suggested })
			: t('discover.mix.suggestion')
	);
	const label = $derived(t('discover.mix.add', { playlist: target?.title ?? '' }));

	let adding = $state(false);
	async function add(e: MouseEvent) {
		e.stopPropagation();
		if (adding || !target) return;
		adding = true;
		try {
			if (liked) await setRating(song, 'like');
			else await addSongsToPlaylist(target, [song]);
			// Both say it themselves when it fails, and the row then stays a suggestion.
			if (liked || savedIn.map[song.video_id]?.includes(target.id))
				await api.keepSuggestion(song.video_id);
		} finally {
			adding = false;
		}
	}
</script>

{#if target}
	<button
		type="button"
		class="flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-full text-muted-foreground transition hover:bg-muted hover:text-foreground disabled:opacity-50"
		title={label}
		aria-label={label}
		disabled={adding}
		onclick={add}
	>
		<HugeiconsIcon icon={PlusSignIcon} class="h-4 w-4" />
	</button>
{/if}
<span class="shrink-0 text-primary" title={why} role="img" aria-label={why}>
	<HugeiconsIcon icon={SparklesIcon} class="h-3.5 w-3.5" />
</span>
