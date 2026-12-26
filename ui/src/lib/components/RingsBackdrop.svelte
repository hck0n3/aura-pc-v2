<script lang="ts">
	// The ground of the license and sign-in screens: Aura's rings, large, in the corner.
	import LogoMark from './LogoMark.svelte';
</script>

<div aria-hidden="true" class="pointer-events-none absolute inset-0 overflow-hidden">
	<LogoMark
		colours
		width={3}
		class="absolute -right-72 top-4 size-[60rem] opacity-20 dark:opacity-25 md:dark:opacity-55"
	/>
	<div class="fade absolute inset-0"></div>
</div>

<style>
	/* What is read stays on the plain background; the rings show in the corner. */
	.fade {
		background:
			linear-gradient(90deg, var(--background) 25%, transparent 80%),
			linear-gradient(0deg, var(--background) 8%, transparent 55%),
			radial-gradient(
				60% 80% at 82% 20%,
				color-mix(in oklab, var(--primary) 22%, transparent),
				transparent 70%
			);
	}
</style>
