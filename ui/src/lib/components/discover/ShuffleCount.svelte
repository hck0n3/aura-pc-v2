<script lang="ts">
	// "12 of 80 heard on shuffle", in the header of a list whose shuffle is under way.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { ShuffleIcon } from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import { shuffleProgress } from '$lib/shufflememory';
	import { t } from '$lib/i18n.svelte';

	let {
		sourceId,
		items,
		total
	}: {
		sourceId?: string;
		items: api.SongItem[];
		/** Set while part of the list isn't loaded: how long the whole of it is. */
		total?: number;
	} = $props();

	let lap = $state.raw<string[]>([]);
	// The rows matter to the backend only to tell an album's id, so a page landing asks nothing.
	const seed = $derived(items.slice(0, 1));
	const known = $derived(items.length > 0);
	let asked = 0;
	function read(id: string, rows: api.SongItem[]) {
		const mine = ++asked;
		api.shuffleHeard(id, rows)
			.then((ids) => mine === asked && (lap = ids))
			.catch(() => {});
	}
	$effect(() => {
		lap = [];
		if (!sourceId || !known) return;
		const id = sourceId;
		read(id, seed);
		const un = api.onShuffleMemory(() => read(id, seed));
		return () => {
			asked++;
			un.then((f) => f());
		};
	});
	const progress = $derived(shuffleProgress(lap, items, total !== undefined));
	const whole = $derived(progress.total ?? total ?? 0);
</script>

{#if progress.heard && progress.heard <= whole}
	<span
		class="flex items-center gap-1.5 text-xs text-muted-foreground tabular-nums"
		title={t('discover.shuffle.count_hint')}
	>
		<HugeiconsIcon icon={ShuffleIcon} class="h-3.5 w-3.5" />
		{t('discover.shuffle.count', { heard: progress.heard, total: whole })}
	</span>
{/if}
