<script lang="ts">
	// The player bar's devices button: send what plays here to another of the user's devices. Only
	// there once this computer is linked, so nobody else sees it.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		ComputerIcon,
		ComputerPhoneSyncIcon,
		SmartPhone01Icon,
		Tablet01Icon,
		Tv01Icon
	} from '@hugeicons/core-free-icons';
	import { buttonVariants } from '$lib/components/ui/button';
	import * as Popover from '$lib/components/ui/popover';
	import * as api from '$lib/api';
	import { devices, otherDevices } from '$lib/devices.svelte';
	import { t } from '$lib/i18n.svelte';

	let open = $state(false);
	const iconOf = (kind: string) =>
		kind === 'pc' ? ComputerIcon : kind === 'tv' ? Tv01Icon : kind === 'tablet' ? Tablet01Icon : SmartPhone01Icon;
</script>

{#if devices.status && devices.status.connection !== 'off'}
	<Popover.Root bind:open>
		<Popover.Trigger
			class={buttonVariants({ variant: open ? 'secondary' : 'ghost', size: 'icon-sm' })}
			aria-label={t('devices.send_to')}
			title={t('devices.send_to')}
		>
			<HugeiconsIcon icon={ComputerPhoneSyncIcon} class="h-5 w-5" />
		</Popover.Trigger>
		<Popover.Content side="top" align="end" class="w-72 p-2">
			<p class="px-2 py-1.5 text-sm font-semibold">{t('devices.send_to')}</p>
			{#each otherDevices() as d (d.id)}
				<button
					class="flex w-full cursor-pointer items-center gap-2.5 rounded-md px-2 py-2 text-left text-sm hover:bg-muted"
					onclick={() => {
						open = false;
						api.deviceSyncSend(d.id);
					}}
				>
					<HugeiconsIcon icon={iconOf(d.kind)} class="size-4 shrink-0 text-muted-foreground" />
					<span class="truncate">{d.name}</span>
				</button>
			{:else}
				<p class="px-2 pb-1.5 text-xs leading-relaxed text-muted-foreground">{t('devices.none')}</p>
			{/each}
		</Popover.Content>
	</Popover.Root>
{/if}
