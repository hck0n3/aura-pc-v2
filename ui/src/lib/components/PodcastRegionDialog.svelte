<script lang="ts">
	// The country whose charts the podcast page shows.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Tick02Icon } from '@hugeicons/core-free-icons';
	import * as Dialog from '$lib/components/ui/dialog';
	import { Input } from '$lib/components/ui/input';
	import { REGIONS, regionName } from '$lib/podcasts';
	import { currentLocale, t } from '$lib/i18n.svelte';

	let {
		open = $bindable(false),
		region,
		onpick
	}: { open?: boolean; region: string; onpick: (code: string) => void } = $props();

	let filter = $state('');
	$effect(() => {
		if (open) filter = '';
	});

	// Accents aside: "mexico" has to find "México".
	const plain = (s: string) =>
		s
			.normalize('NFD')
			.replace(/\p{M}/gu, '')
			.toLowerCase();
	const all = $derived(REGIONS.map((code) => ({ code, name: regionName(code, currentLocale.id) })));
	const list = $derived(all.filter((r) => plain(r.name).includes(plain(filter.trim()))));
</script>

<Dialog.Root bind:open>
	<Dialog.Content class="sm:max-w-sm">
		<Dialog.Header>
			<Dialog.Title>{t('podcasts.region')}</Dialog.Title>
			<Dialog.Description>{t('podcasts.region_desc')}</Dialog.Description>
		</Dialog.Header>
		<Input
			bind:value={filter}
			placeholder={t('podcasts.region_search')}
			aria-label={t('podcasts.region_search')}
		/>
		<div class="-mx-2 h-72 overflow-y-auto">
			{#each list as r (r.code)}
				<button
					class="flex w-full cursor-pointer items-center justify-between rounded-lg px-2 py-2 text-left text-sm hover:bg-accent/10 {r.code ===
					region
						? 'font-medium text-primary'
						: ''}"
					aria-pressed={r.code === region}
					onclick={() => {
						onpick(r.code);
						open = false;
					}}
				>
					{r.name}
					{#if r.code === region}<HugeiconsIcon icon={Tick02Icon} class="h-4 w-4" />{/if}
				</button>
			{:else}
				<p class="px-2 text-sm text-muted-foreground">{t('common.nothing_found')}</p>
			{/each}
		</div>
	</Dialog.Content>
</Dialog.Root>
