<!-- What a version brings, one short line each: in the update notice and on the first start after it. -->
<script lang="ts">
	import type { NewsItem } from '$lib/newsitems';

	let { items }: { items: NewsItem[] } = $props();
</script>

<ul class="ml-4 list-disc space-y-1.5 text-muted-foreground marker:text-primary">
	{#each items as item}
		<li>
			{#if item.title}<strong class="font-medium text-foreground">{item.title}{item.text ? ':' : ''}</strong>{/if}
			{item.text}
		</li>
	{/each}
</ul>
