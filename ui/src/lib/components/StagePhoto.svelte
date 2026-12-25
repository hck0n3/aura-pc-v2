<script lang="ts">
	// The photo behind a whole page, from the window's top edge. A new one takes over once it has
	// loaded, so the page is never without one in between.
	import { fade } from 'svelte/transition';
	import { thumb, wideThumb } from '$lib/thumb';

	let { url }: { url: string | undefined } = $props();

	let shown = $state<string>();
	$effect(() => {
		const from = url;
		if (!from) return void (shown = undefined);
		let gone = false;
		// Not every size is served: the picture as it came stands in, then none.
		const wide = /=w(\d+)-h(\d+)/.exec(from);
		const large = wide && wide[1] !== wide[2] ? wideThumb(from, 1920) : thumb(from, 1200)!;
		const load = (src: string, next?: string) => {
			const img = new Image();
			img.onload = () => !gone && (shown = src);
			img.onerror = () => !gone && (next ? load(next) : (shown = undefined));
			img.src = src;
		};
		load(large, from);
		return () => (gone = true);
	});
</script>

<div
	class="page-wash pointer-events-none absolute right-0 top-0 -z-10 h-screen overflow-hidden"
	aria-hidden="true"
>
	{#if shown}
		{#key shown}
			<img
				src={shown}
				alt=""
				draggable="false"
				transition:fade={{ duration: 450 }}
				class="absolute inset-0 h-full w-full object-cover object-[center_25%]"
			/>
		{/key}
	{:else}
		<div
			class="absolute inset-0 opacity-30"
			style="background:radial-gradient(90% 80% at 75% 0%, var(--primary) 0%, transparent 70%)"
		></div>
	{/if}
	<div
		class="absolute inset-0 bg-gradient-to-r from-background/85 via-background/40 via-40% to-background/10"
	></div>
	<div
		class="absolute inset-0 bg-gradient-to-b from-background/45 via-transparent via-25% to-background to-90%"
	></div>
</div>
