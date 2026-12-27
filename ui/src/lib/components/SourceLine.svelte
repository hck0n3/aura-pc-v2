<script lang="ts">
	// Where the song playing comes from: the user's cloud, this computer or streaming, as on Android
	// (`AuraPlayingSourceLine`).
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { CloudIcon, ComputerIcon } from '@hugeicons/core-free-icons';
	import { sourceText } from '$lib/songsource';
	import type { SongSource } from '$lib/api';
	import AuraRings from './AuraRings.svelte';

	let {
		source,
		downloaded = false,
		class: klass = ''
	}: { source?: SongSource; downloaded?: boolean; class?: string } = $props();
</script>

{#if source}
	<span
		data-source={source}
		class="flex w-fit items-center gap-1 whitespace-nowrap font-semibold {source === 'cloud'
			? 'text-primary'
			: 'text-muted-foreground'} {klass}"
	>
		{#if source === 'streaming'}
			<AuraRings class="size-[1.15em] shrink-0" />
		{:else}
			<!-- Keyed: HugeiconsIcon freezes `icon` at mount. -->
			{#key source}
				<HugeiconsIcon
					icon={source === 'cloud' ? CloudIcon : ComputerIcon}
					class="size-[1.15em] shrink-0"
				/>
			{/key}
		{/if}
		{sourceText(source, downloaded)}
	</span>
{/if}
