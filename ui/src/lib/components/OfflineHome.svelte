<!-- Home while offline: the music that plays with no connection, and why it is being shown. -->
<script lang="ts">
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Folder01Icon, NoInternetIcon, Wifi01Icon } from '@hugeicons/core-free-icons';
	import { goto } from '$app/navigation';
	import { Button } from '$lib/components/ui/button';
	import Downloads from '$lib/components/Downloads.svelte';
	import { offline, setOfflineMode } from '$lib/offline.svelte';
	import { toast } from '$lib/player.svelte';
	import { t } from '$lib/i18n.svelte';

	const backOnline = () => setOfflineMode(false).catch((e) => toast.error(String(e)));
</script>

<div class="px-6 pt-6">
	<div class="flex flex-wrap items-center gap-4 rounded-xl border bg-card/40 p-4">
		<span class="grid size-11 shrink-0 place-items-center rounded-full bg-primary/15 text-primary">
			<HugeiconsIcon icon={NoInternetIcon} class="size-5" />
		</span>
		<div class="min-w-0 flex-1 basis-60">
			<h1 class="font-heading text-lg font-bold">
				{offline.manual ? t('offline.mode') : t('offline.title')}
			</h1>
			<p class="text-sm text-muted-foreground">
				{offline.manual ? t('offline.hint_manual') : t('offline.hint_auto')}
			</p>
		</div>
		<Button variant="outline" size="sm" class="gap-2" onclick={() => goto('/library?tab=local')}>
			<HugeiconsIcon icon={Folder01Icon} class="h-4 w-4" /> {t('offline.on_this_computer')}
		</Button>
		{#if offline.manual}
			<Button size="sm" class="gap-2" onclick={backOnline}>
				<HugeiconsIcon icon={Wifi01Icon} class="h-4 w-4" /> {t('offline.back')}
			</Button>
		{/if}
	</div>
</div>
<Downloads />
