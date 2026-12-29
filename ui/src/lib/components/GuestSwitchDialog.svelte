<!-- Into guest mode, with memory or without, or out of it, once confirmed. -->
<script lang="ts">
	import { Clock01Icon, Delete02Icon, UserSwitchIcon } from '@hugeicons/core-free-icons';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { toast } from '$lib/player.svelte';
	import * as AlertDialog from '$lib/components/ui/alert-dialog';
	import * as Dialog from '$lib/components/ui/dialog';
	import { guestRemembers, isGuest, switchGuestMode } from '$lib/guest';
	import { t } from '$lib/i18n.svelte';

	let { open = $bindable(false) }: { open?: boolean } = $props();
	let busy = $state(false);

	/** Ends with the app closing, so the dialog stays up and busy unless it failed. */
	async function changeProfile(remember = false) {
		busy = true;
		try {
			await switchGuestMode(remember);
		} catch (e) {
			open = false;
			busy = false;
			toast.error(String(e));
		}
	}
</script>

{#snippet choice(remember: boolean, icon: typeof Clock01Icon, title: string, desc: string)}
	<button
		type="button"
		disabled={busy}
		class="flex w-full cursor-pointer items-center gap-4 rounded-3xl bg-foreground/5 p-4 text-left ring-1 ring-foreground/10 transition-colors outline-none hover:bg-foreground/10 focus-visible:ring-2 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-50"
		onclick={() => changeProfile(remember)}
	>
		<span class="grid size-11 shrink-0 place-items-center rounded-full bg-primary/15 text-primary">
			<HugeiconsIcon {icon} strokeWidth={2} class="size-5" />
		</span>
		<span class="min-w-0">
			<span class="block text-base font-semibold">{title}</span>
			<span class="block text-muted-foreground">{desc}</span>
		</span>
	</button>
{/snippet}

{#if isGuest}
	<AlertDialog.Root bind:open>
		<AlertDialog.Content>
			<AlertDialog.Header>
				<AlertDialog.Media class="text-muted-foreground">
					<HugeiconsIcon icon={UserSwitchIcon} />
				</AlertDialog.Media>
				<AlertDialog.Title>{t('guest.exit')}</AlertDialog.Title>
				<AlertDialog.Description>
					{guestRemembers ? t('guest.exit_body_memory') : t('guest.exit_body')}
				</AlertDialog.Description>
			</AlertDialog.Header>
			<AlertDialog.Footer>
				<AlertDialog.Cancel disabled={busy}>{t('common.cancel')}</AlertDialog.Cancel>
				<AlertDialog.Action onclick={() => changeProfile()} disabled={busy}>
					{t('guest.exit_confirm')}
				</AlertDialog.Action>
			</AlertDialog.Footer>
		</AlertDialog.Content>
	</AlertDialog.Root>
{:else}
	<Dialog.Root bind:open={() => open, (o) => !busy && (open = o)}>
		<Dialog.Content stacked class="sm:max-w-md">
			<Dialog.Header>
				<Dialog.Title>{t('guest.mode')}</Dialog.Title>
				<Dialog.Description>{t('guest.enter_body')}</Dialog.Description>
			</Dialog.Header>
			<div class="flex flex-col gap-3">
				{@render choice(true, Clock01Icon, t('guest.with_memory'), t('guest.with_memory_desc'))}
				{@render choice(false, Delete02Icon, t('guest.without_memory'), t('guest.without_memory_desc'))}
			</div>
		</Dialog.Content>
	</Dialog.Root>
{/if}
