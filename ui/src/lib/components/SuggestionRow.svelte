<script lang="ts">
	// What a completion row holds, in the search field and in the Ctrl+K palette: the photo or cover of
	// what it names (the search glyph until it is known), its words, and a clock on a search made before.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Search01Icon, HistoryIcon } from '@hugeicons/core-free-icons';
	import type { SuggestionPicture } from '$lib/api';
	import { thumb } from '$lib/thumb';

	let {
		text,
		history,
		picture
	}: { text: string; history: boolean; picture: SuggestionPicture | null } = $props();
	let broken = $state<string>();
</script>

<span
	class="grid h-10 w-10 shrink-0 place-items-center overflow-hidden bg-muted {picture?.artist
		? 'rounded-full'
		: 'rounded-md'}"
>
	{#if picture && broken !== picture.url}
		<img
			src={thumb(picture.url, 400)}
			alt=""
			class="h-full w-full object-cover"
			onerror={() => (broken = picture.url)}
		/>
	{:else}
		<HugeiconsIcon icon={Search01Icon} class="h-4 w-4 text-muted-foreground" />
	{/if}
</span>
<span class="min-w-0 flex-1 truncate text-sm">{text}</span>
{#if history}
	<HugeiconsIcon icon={HistoryIcon} class="h-4 w-4 shrink-0 text-muted-foreground" />
{/if}
