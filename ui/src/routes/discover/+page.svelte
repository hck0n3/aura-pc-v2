<script lang="ts">
	// Four ways to find music that isn't in the library: what the followed artists released, live
	// radio, the song playing around you, and what the app learned about your taste.
	import { page } from '$app/state';
	import { goto } from '$app/navigation';
	import * as Tabs from '$lib/components/ui/tabs';
	import Releases from '$lib/components/discover/Releases.svelte';
	import LiveRadio from '$lib/components/discover/LiveRadio.svelte';
	import Recognize from '$lib/components/discover/Recognize.svelte';
	import MyTaste from '$lib/components/discover/MyTaste.svelte';
	import { t } from '$lib/i18n.svelte';

	const TABS = ['releases', 'radio', 'listen', 'taste'] as const;
	// In the URL, so going back from an album lands on the tab it was opened from.
	const tab = $derived(TABS.find((x) => x === page.url.searchParams.get('tab')) ?? 'releases');
</script>

<div class="p-6">
	<h1 class="mb-4 font-heading text-3xl font-bold tracking-tight">{t('discover.title')}</h1>
	<Tabs.Root
		value={tab}
		onValueChange={(v) => goto(`/discover?tab=${v}`, { replaceState: true, keepFocus: true })}
	>
		<Tabs.List class="mb-5">
			{#each TABS as x (x)}
				<Tabs.Trigger value={x} class="px-3">{t(`discover.tabs.${x}`)}</Tabs.Trigger>
			{/each}
		</Tabs.List>
	</Tabs.Root>
	{#if tab === 'releases'}
		<Releases />
	{:else if tab === 'radio'}
		<LiveRadio />
	{:else if tab === 'listen'}
		<Recognize />
	{:else}
		<MyTaste />
	{/if}
</div>
