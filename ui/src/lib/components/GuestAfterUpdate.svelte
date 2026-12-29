<!-- Updated while a guest was in: Aura opens as the guest again, with none of the owner's music, which
     looks like an update that lost it all (`$lib/news.svelte`). -->
<script lang="ts">
	import { toast } from '$lib/player.svelte';
	import * as AlertDialog from '$lib/components/ui/alert-dialog';
	import { guestRemembers, switchGuestMode } from '$lib/guest';
	import { t } from '$lib/i18n.svelte';
	import { news } from '$lib/news.svelte';

	let busy = $state(false);

	async function back() {
		busy = true;
		try {
			await switchGuestMode();
		} catch (e) {
			busy = false;
			news.asGuest = false;
			toast.error(String(e));
		}
	}
</script>

<AlertDialog.Root open={news.asGuest} onOpenChange={(open) => !open && !busy && (news.asGuest = false)}>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{t('guest.here')}</AlertDialog.Title>
			<AlertDialog.Description>
				{guestRemembers ? t('guest.after_update_memory') : t('guest.after_update')}
			</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel disabled={busy}>{t('guest.stay')}</AlertDialog.Cancel>
			<AlertDialog.Action onclick={back} disabled={busy}>{t('guest.back')}</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
