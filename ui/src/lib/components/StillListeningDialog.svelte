<!-- «Still listening?» after three hours of music (still_listening.rs). Rust owns the minute it
     waits: it takes the question down when it runs out, or when the music is started again. -->
<script lang="ts">
	import { onMount } from 'svelte';
	import * as api from '$lib/api';
	import * as AlertDialog from '$lib/components/ui/alert-dialog';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { HeadphonesIcon } from '@hugeicons/core-free-icons';
	import { toast } from '$lib/player.svelte';
	import { t } from '$lib/i18n.svelte';

	let open = $state(false);

	onMount(() => {
		const un = api.onStillListening((asking) => (open = asking));
		// The page can load, or reload, with the question already up.
		api.stillListeningAsking().then((asking) => (open = asking)).catch(() => {});
		return () => un.then((u) => u());
	});

	function answer(yes: boolean) {
		open = false;
		api.answerStillListening(yes).catch((e) => toast.error(String(e)));
	}
</script>

<AlertDialog.Root bind:open={() => open, (o) => !o && open && answer(false)}>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Media class="text-primary">
				<HugeiconsIcon icon={HeadphonesIcon} />
			</AlertDialog.Media>
			<AlertDialog.Title>{t('still_listening.title')}</AlertDialog.Title>
			<AlertDialog.Description>{t('still_listening.body')}</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{t('still_listening.no')}</AlertDialog.Cancel>
			<AlertDialog.Action onclick={() => answer(true)}>{t('still_listening.yes')}</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
