<script lang="ts">
	// The emblem on a mood card: one still shape per mood, drawn in a 100x100 box like Android's
	// (`AuraTopPickMoodArt.kt`). Its colours are artwork, not theme tokens.
	import type { Mood } from '$lib/toppicks';

	let { mood, stroke }: { mood: Mood; stroke: string } = $props();

	const spiral = (() => {
		const turns = 5.5;
		let d = '';
		for (let i = 0; i <= 240; i++) {
			const a = (i / 240) * turns * Math.PI * 2;
			const r = (i / 240) * 42;
			d += `${i ? 'L' : 'M'}${(50 + r * Math.cos(a)).toFixed(1)} ${(50 + r * Math.sin(a)).toFixed(1)}`;
		}
		return d;
	})();
	const HEART =
		'M50 86C20 64 9 48 9 32C9 19 19 11 30 11C39 11 46 16 50 24C54 16 61 11 70 11C81 11 91 19 91 32C91 48 80 64 50 86Z';
</script>

<svg
	viewBox="0 0 100 100"
	fill="none"
	{stroke}
	stroke-width="2.2"
	stroke-linejoin="round"
	stroke-linecap="round"
	class="h-full w-full"
	aria-hidden="true"
>
	{#if mood === 'energy'}
		<path
			d="M48.6 12.3L88.6 12.3L53.2 50.9L87.7 50.9L11.4 89.5L40.9 61.4L10.5 61.4Z"
			fill={stroke}
			fill-opacity="0.18"
		/>
	{:else if mood === 'relax'}
		<ellipse cx="50" cy="17" rx="22" ry="9" />
		<ellipse cx="50" cy="38" rx="34" ry="14" />
		<ellipse cx="50" cy="66" rx="42" ry="18" />
	{:else if mood === 'feeling_blue'}
		<path d={spiral} />
	{:else if mood === 'feel_good'}
		<path
			d="M50 6Q55 45 94 50Q55 55 50 94Q45 55 6 50Q45 45 50 6Z"
			fill={stroke}
			fill-opacity="0.18"
		/>
		<path d="M50 24Q52.5 47.5 76 50Q52.5 52.5 50 76Q47.5 52.5 24 50Q47.5 47.5 50 24Z" />
	{:else if mood === 'focus'}
		{#each [12, 22, 32, 42] as r (r)}<circle cx="50" cy="50" {r} />{/each}
	{:else}
		<path d={HEART} stroke-dasharray={mood === 'heartbreak' ? '5 6' : undefined} />
		<path
			d={HEART}
			transform="translate(20 19) scale(.6)"
			stroke-dasharray={mood === 'heartbreak' ? '6 8' : undefined}
		/>
	{/if}
</svg>
