<script lang="ts">
	// What is known of an album or a playlist, in its header under the search box.
	let { title, facts }: { title: string; facts: { label: string; value?: string }[] } = $props();
	const known = $derived(facts.filter((f) => f.value));
</script>

{#if known.length}
	<section class="rounded-2xl border bg-card/70 p-4">
		<h2 class="font-heading text-sm font-bold">{title}</h2>
		<dl class="mt-2.5 grid grid-cols-[1.4fr_1fr_1fr] gap-x-4 gap-y-2 text-[13px] leading-snug">
			{#each known as fact (fact.label)}
				<div class="min-w-0">
					<dt class="text-muted-foreground">{fact.label}</dt>
					<dd class="font-medium">{fact.value}</dd>
				</div>
			{/each}
		</dl>
	</section>
{/if}
