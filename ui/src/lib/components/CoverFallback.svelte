<script lang="ts">
	// What stands in for a cover that is missing or didn't load: the same Aura picture as on Android
	// (`AuraBrandCover.kt`). Fills its parent and takes its corners. The small one is a closer crop, so
	// the rings still read at 40px; `large` is the whole picture, for the player.
	//
	// `late` is for one that sits under a cover still on its way: it waits 400ms, as on Android, so a
	// cover that arrives in time never shows the logo first.
	import large_ from '$lib/assets/aura-cover.webp';
	import small from '$lib/assets/aura-cover-small.webp';

	let {
		large = false,
		late = false,
		class: className = ''
	}: { large?: boolean; late?: boolean; class?: string } = $props();
</script>

<img
	src={large ? large_ : small}
	alt=""
	draggable="false"
	data-cover-fallback
	class="h-full w-full rounded-[inherit] object-cover {late ? 'late' : ''} {className}"
/>

<style>
	.late {
		animation: arrive 0s 400ms both;
	}
	@keyframes arrive {
		from {
			visibility: hidden;
		}
		to {
			visibility: visible;
		}
	}
</style>
