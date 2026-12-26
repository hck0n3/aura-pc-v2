<script lang="ts">
	// A coloured way into the user's own music: a genre, a year, a folder, or a whole view of it.
	import { fitName } from '$lib/fittitle.svelte';
	import { coverMissed } from '$lib/cover';
	import { thumb } from '$lib/thumb';
	import type { Snippet } from 'svelte';

	let {
		title,
		line = '',
		faces = [],
		colors,
		active,
		menu,
		onclick
	}: {
		title: string;
		line?: string;
		faces?: string[];
		/** The two ends of its gradient. */
		colors: string;
		active?: boolean;
		/** Its ⋯ button, on the corner. */
		menu?: Snippet;
		onclick: () => void;
	} = $props();
	const SLOTS = ['right-14 top-11 -rotate-6', 'right-0 top-8 rotate-[9deg]'];
</script>

<div class="group/tile relative" data-ctx>
	<button
		data-ctx-button
		class="relative flex h-[7.25rem] w-full flex-col items-start justify-start cursor-pointer overflow-hidden rounded-3xl px-4 py-3.5 text-left text-white hover:brightness-110 {active
			? 'ring-2 ring-foreground'
			: ''}"
		style="background:linear-gradient(135deg, {colors})"
		aria-pressed={active}
		{onclick}
	>
		{#each faces.slice(0, 2) as face, i (i)}
			<img
				src={thumb(face, 200)}
				alt=""
				loading="lazy"
				draggable="false"
				onerror={coverMissed}
				class="absolute h-[4.75rem] w-[4.75rem] rounded-xl object-cover shadow-lg {faces.length === 1
					? SLOTS[1]
					: SLOTS[i]}"
			/>
		{/each}
		<span class="relative block w-full text-lg font-bold leading-tight [overflow-wrap:anywhere]" {@attach fitName(title)}>
			{title}
		</span>
		{#if line}<span class="relative block text-xs text-white/85">{line}</span>{/if}
	</button>
	{@render menu?.()}
</div>
