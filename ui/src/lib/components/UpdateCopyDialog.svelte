<!-- The copy before an update could not be saved: try again, or update without it. -->
<script lang="ts">
	import * as AlertDialog from '$lib/components/ui/alert-dialog';
	import { t } from '$lib/i18n.svelte';
	import { updateState } from '$lib/updater.svelte';

	function go(what: 'retry' | 'anyway') {
		const failed = updateState.copyFailed;
		updateState.copyFailed = null;
		failed?.[what]();
	}
</script>

<AlertDialog.Root
	bind:open={() => !!updateState.copyFailed, (v) => !v && (updateState.copyFailed = null)}
>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{t('settings.about.copy_failed_title')}</AlertDialog.Title>
			<AlertDialog.Description>{t('settings.about.copy_failed_desc')}</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel onclick={() => go('anyway')}>
				{t('settings.about.update_anyway')}
			</AlertDialog.Cancel>
			<AlertDialog.Action onclick={() => go('retry')}>{t('common.retry')}</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
