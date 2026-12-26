<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// The day's mixes side by side: each is a handful of songs around one the listener loves, so all of
	// it fits on the page and there is nothing to open.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { PlayIcon, SparklesIcon } from '@hugeicons/core-free-icons';
	import SectionHeading from './SectionHeading.svelte';
	import TrackRow from './TrackRow.svelte';
	import type { SmartShelf } from '$lib/api';
	import { asSong } from '$lib/browse';
	import { openAddToPlaylist, playback } from '$lib/player.svelte';
	import { playShelf, shelfTitle, smartTitle } from '$lib/smarthome.svelte';
	import { t } from '$lib/i18n.svelte';

	let { mixes }: { mixes: SmartShelf[] } = $props();
</script>

<section>
	<SectionHeading title={smartTitle('@mixes')} icon={SparklesIcon} />
	<div class="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
		{#each mixes as mix (mix.name)}
			{@const title = shelfTitle(mix)}
			<div class="min-w-0 rounded-2xl bg-card/60 p-3">
				<div class="mb-1 flex items-center gap-2 px-2">
					<h3 class="min-w-0 flex-1 font-heading text-base font-bold [overflow-wrap:anywhere]" {@attach fitName(title)}>{title}</h3>
					<button
						onclick={() => playShelf(mix)}
						aria-label={t('a11y.play_item', { title })}
						class="grid h-9 w-9 shrink-0 cursor-pointer place-items-center rounded-full bg-primary text-primary-foreground transition-transform hover:scale-105"
					>
						<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" />
					</button>
				</div>
				{#each mix.items.map(asSong) as song, i (song.video_id)}
					<TrackRow
						{song}
						compact
						active={playback.now?.videoId === song.video_id}
						onplay={() => playShelf(mix, i)}
						onAdd={() => openAddToPlaylist(song)}
					/>
				{/each}
			</div>
		{/each}
	</div>
</section>
