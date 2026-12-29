<!-- An empty library in guest mode is not a lost one: whose this is, and the way back to the owner's. -->
<script lang="ts">
	import { UserSwitchIcon } from '@hugeicons/core-free-icons';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Button } from '$lib/components/ui/button';
	import { guestRemembers } from '$lib/guest';
	import { t } from '$lib/i18n.svelte';
	import GuestSwitchDialog from './GuestSwitchDialog.svelte';

	let { cloud = false }: { cloud?: boolean } = $props();
	let open = $state(false);
</script>

<div
	class="mb-6 flex flex-wrap items-center gap-4 rounded-3xl border border-primary/40 bg-primary/10 px-5 py-4"
>
	<HugeiconsIcon icon={UserSwitchIcon} class="h-6 w-6 shrink-0 text-primary" />
	<div class="min-w-60 flex-1">
		<p class="font-semibold">{t('guest.here')}</p>
		<p class="mt-0.5 text-sm text-muted-foreground">
			{#if !cloud}
				{t('guest.library_kept')}
			{:else}
				{guestRemembers ? t('guest.cloud_kept_memory') : t('guest.cloud_kept')}
			{/if}
		</p>
	</div>
	<Button class="rounded-full" onclick={() => (open = true)}>{t('guest.back')}</Button>
</div>
<GuestSwitchDialog bind:open />
