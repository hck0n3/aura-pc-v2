<!-- Into guest mode or out of it, once confirmed. -->
<script lang="ts">
	import { UserSwitchIcon } from '@hugeicons/core-free-icons';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { toast } from '$lib/player.svelte';
	import * as AlertDialog from '$lib/components/ui/alert-dialog';
	import { isGuest, switchGuestMode } from '$lib/guest';
	import { t } from '$lib/i18n.svelte';

	let { open = $bindable(false) }: { open?: boolean } = $props();
	let busy = $state(false);

	/** Ends with the app closing, so the dialog stays up and busy unless it failed. */
	async function changeProfile() {
		busy = true;
		try {
			await switchGuestMode();
		} catch (e) {
			open = false;
			busy = false;
			toast.error(String(e));
		}
	}
</script>

<AlertDialog.Root bind:open>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Media class="text-muted-foreground">
				<HugeiconsIcon icon={UserSwitchIcon} />
			</AlertDialog.Media>
			<AlertDialog.Title>{isGuest ? t('guest.exit') : t('guest.mode')}</AlertDialog.Title>
			<AlertDialog.Description>
				{isGuest ? t('guest.exit_body') : t('guest.enter_body')}
			</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel disabled={busy}>{t('common.cancel')}</AlertDialog.Cancel>
			<AlertDialog.Action onclick={changeProfile} disabled={busy}>
				{isGuest ? t('guest.exit_confirm') : t('guest.enter_confirm')}
			</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
