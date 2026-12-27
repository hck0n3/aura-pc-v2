<script lang="ts">
	// Says whether the user is subscribed to an artist of their own files.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Tick02Icon } from '@hugeicons/core-free-icons';
	import { isFollowed, watchFollowed } from '$lib/followed.svelte';
	import { t } from '$lib/i18n.svelte';

	let { name, class: cls = '' }: { name: string; class?: string } = $props();
	watchFollowed();
	// What the files that name nobody are kept under (`local::UNKNOWN_ARTIST`).
	const on = $derived(name === 'Unknown artist' ? undefined : isFollowed(name));
</script>

{#if on !== undefined}
	<div class="flex items-center gap-1 {on ? 'font-semibold text-primary' : 'text-muted-foreground'} {cls}">
		{#if on}<HugeiconsIcon icon={Tick02Icon} class="h-3.5 w-3.5 shrink-0" />{/if}
		<span>{on ? t('artist.subscribed') : t('artist.not_subscribed')}</span>
	</div>
{/if}
