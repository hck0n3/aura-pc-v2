<script lang="ts">
	// Aura's play button: the scalloped badge of Android and of Home's header. Sized by its class.
	import { scallop } from '$lib/homehero';

	let {
		label,
		onclick,
		disabled = false,
		playing = false,
		class: extra = 'h-20 w-20'
	}: { label: string; onclick: () => void; disabled?: boolean; playing?: boolean; class?: string } = $props();
	const badge = scallop();
</script>

<button
	type="button"
	{disabled}
	aria-label={label}
	title={label}
	class="relative grid shrink-0 cursor-pointer place-items-center text-primary-foreground transition-transform hover:scale-105 active:scale-95 disabled:pointer-events-none disabled:opacity-[0.38] {extra}"
	onclick={(e) => {
		e.stopPropagation();
		onclick();
	}}
>
	<svg viewBox="0 0 100 100" class="absolute inset-0 fill-primary drop-shadow-lg" aria-hidden="true">
		<path d={badge} />
	</svg>
	<svg viewBox="0 0 24 24" class="relative ml-[5%] h-[40%] w-[40%] fill-current" aria-hidden="true">
		{#if playing}
			<path d="M6.5 4h2.6a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H6.5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1Zm7.4 0h2.6a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1h-2.6a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1Z" />
		{:else}
			<path d="M6 4.2v15.6a1 1 0 0 0 1.5.87l13-7.8a1 1 0 0 0 0-1.74l-13-7.8A1 1 0 0 0 6 4.2Z" />
		{/if}
	</svg>
</button>
