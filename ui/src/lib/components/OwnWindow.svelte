<script lang="ts">
	// The part of a list of the user's own music that is on screen, inside the page's scroller: the
	// rest of it, up to hundreds of thousands of rows, is only height.
	// ponytail: WebKit's boxes end at 33 million px, some 590,000 rows of 56.
	import type { Snippet } from 'svelte';
	import { rowWindow } from '$lib/rows';

	let {
		total,
		rowPx,
		per = 1,
		overscan = 8,
		under,
		want,
		at = $bindable(0),
		row
	}: {
		/** Items, `per` to a row. */
		total: number;
		rowPx: number;
		per?: number;
		overscan?: number;
		/** How much of the page's top is behind what stays there, px. */
		under: number;
		/** Items `from` to `to` are drawn. */
		want: (from: number, to: number) => void;
		/** The first item in view. */
		at?: number;
		row: Snippet<[number]>;
	} = $props();

	let top = $state(0);
	let height = $state(0);
	let box = $state<HTMLElement>();
	const win = $derived(rowWindow(top + under, height, Math.ceil(total / per), rowPx, overscan));
	const start = $derived(win.start);
	const end = $derived(win.end);
	$effect(() => want(start * per, Math.min(total, end * per)));
	$effect(() => {
		at = Math.min(total, Math.max(0, Math.round((top + under) / rowPx)) * per);
	});

	/** Item `i` at the top of the page, under what floats there. */
	export function show(i: number) {
		const main = box?.closest('[data-app-main]');
		if (main) main.scrollTop += Math.floor(i / per) * rowPx - top - under;
	}

	function watch(node: HTMLElement) {
		const main = node.closest<HTMLElement>('[data-app-main]')!;
		const read = () => {
			// The page is hidden while the big player covers it, and has no size then.
			if (!main.clientHeight) return;
			height = main.clientHeight;
			top = main.getBoundingClientRect().top - node.getBoundingClientRect().top;
		};
		read();
		main.addEventListener('scroll', read, { passive: true });
		// A frame later: what it draws changes the very sizes being told of.
		let frame = 0;
		const ro = new ResizeObserver(() => {
			cancelAnimationFrame(frame);
			frame = requestAnimationFrame(read);
		});
		ro.observe(main);
		// What is above it grows and shrinks: the photo, the counts.
		if (node.parentElement) ro.observe(node.parentElement);
		return () => {
			cancelAnimationFrame(frame);
			main.removeEventListener('scroll', read);
			ro.disconnect();
		};
	}
</script>

<div bind:this={box} {@attach watch} style="height:{Math.ceil(total / per) * rowPx}px;overflow-anchor:none">
	<div style="transform:translateY({start * rowPx}px)">
		{#each { length: end - start } as _, i (start + i)}
			{@render row(start + i)}
		{/each}
	</div>
</div>
