<script module lang="ts">
	let pen: CanvasRenderingContext2D | null = null;
	/** How wide `s` is in the poster face at size 100. */
	function width(s: string): number {
		pen ??= document.createElement('canvas').getContext('2d');
		if (!pen) return s.length * 60;
		pen.font = `${GIANT_WEIGHT} 100px "Inter Variable"`;
		return pen.measureText(s).width + s.length * GIANT_SPACING * 100;
	}
</script>

<script lang="ts">
	// Words in the poster face, as large as their room lets them be (`fitText`): never cut short of the
	// smallest size, never a word split in two.
	import { fitText, GIANT_LEADING, GIANT_SPACING, GIANT_WEIGHT } from '$lib/wrappedlook';

	let {
		text,
		max,
		lines = 2,
		class: extra = ''
	}: { text: string; max: number; lines?: number; class?: string } = $props();
	let room = $state(0);
	// Measured before the face is in, the size would be another font's.
	let ready = $state(document.fonts.check(`${GIANT_WEIGHT} 100px "Inter Variable"`));
	$effect(() => {
		if (!ready) document.fonts.load(`${GIANT_WEIGHT} 100px "Inter Variable"`).finally(() => (ready = true));
	});
	const set = $derived(
		room && ready ? fitText(text, room, width, { max, lines }) : { size: 24, lines: [text] }
	);
</script>

<span class="block w-full min-w-0 {extra}" bind:clientWidth={room}>
	<span
		class="block [overflow-wrap:anywhere] {room && ready ? '' : 'invisible'}"
		style="font-family:'Inter Variable',sans-serif;font-weight:{GIANT_WEIGHT};font-size:{set.size}px;line-height:{GIANT_LEADING};letter-spacing:{GIANT_SPACING}em"
	>
		{#each set.lines as line, i (i)}<span class="block">{line}</span>{' '}{/each}
	</span>
</span>
