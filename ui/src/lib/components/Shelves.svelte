<script lang="ts">
	// A page's shelves, a short one sharing its line with its neighbour (`shelfRows`): "Other
	// versions" is often a single record, and a line of its own was mostly empty.
	import Shelf from './Shelf.svelte';
	import { FEW, shelfRows, type ShelfRow } from '$lib/shelfrows';

	let { sections }: { sections: ShelfRow[] } = $props();
	const rows = $derived(shelfRows(sections.filter((s) => s.items.length)));

	// A card's slot and its gap (`Shelf`), playlists' being a rem wider. Two at least, for the title.
	const width = (s: ShelfRow) =>
		Math.max(2, s.items.length) * (s.items[0]?.kind === 'playlist' ? 11.5 : 10.5);
</script>

{#each rows as row, r (r + ':' + row[0].title)}
	{#if row.length === 1}
		<Shelf title={row[0].title} items={row[0].items} onMore={row[0].onMore} videos />
	{:else}
		{@const stretch = row[1].items.length > FEW || row[0].items.length <= FEW ? 1 : 0}
		<!-- The longer one takes what is left. In a window too narrow for both they stack. -->
		<div class="flex flex-wrap gap-x-6 gap-y-8">
			{#each row as s, i (i + ':' + s.title)}
				<div class="min-w-0 max-w-full" style="flex: {i === stretch ? '1 1 22rem' : `0 1 ${width(s)}rem`}">
					<Shelf title={s.title} items={s.items} onMore={s.onMore} videos />
				</div>
			{/each}
		</div>
	{/if}
{/each}
