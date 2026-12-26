<script lang="ts">
	// Bring some of the cloud's songs to this computer, and take them off again. Nothing is drawn for
	// music that is on this computer already.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { CloudDownloadIcon, Delete02Icon } from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import { Button } from '$lib/components/ui/button';
	import { t } from '$lib/i18n.svelte';
	import { keepOffline, kept, letGo } from '$lib/own.svelte';

	let { ask }: { ask: api.OwnAsk } = $props();
	let there = $state(0);
	let here = $state(0);
	const key = $derived(JSON.stringify({ ...ask, source: 'cloud', view: 'songs' }));
	$effect(() => {
		void [kept.status?.songs, kept.status?.waiting];
		const now = key;
		const of = JSON.parse(now) as api.OwnAsk;
		Promise.all([api.ownFind(of), api.ownFind({ ...of, mark: 'kept' })])
			.then(([all, some]) => {
				if (now === key) [there, here] = [all.total, some.total];
			})
			.catch(() => {});
	});
	const which = (): api.OwnWhich => ({ ask: JSON.parse(key) });
</script>

{#if here < there}
	<Button size="sm" variant="outline" class="gap-2 rounded-full" onclick={() => keepOffline(which())}>
		<HugeiconsIcon icon={CloudDownloadIcon} class="h-4 w-4" />
		{t('own.keep')}
	</Button>
{/if}
{#if here}
	<Button size="sm" variant="outline" class="gap-2 rounded-full" onclick={() => letGo(which())}>
		<HugeiconsIcon icon={Delete02Icon} class="h-4 w-4" />
		{t('own.let_go')}
	</Button>
{/if}
