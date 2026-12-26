<script lang="ts">
	// Asked when a list whose shuffle was left halfway is shuffled again (`askShuffleMemory`).
	import * as Dialog from '$lib/components/ui/dialog';
	import { Button } from '$lib/components/ui/button';
	import { ui, type ShuffleAnswer } from '$lib/player.svelte';
	import { t } from '$lib/i18n.svelte';

	function answer(a: ShuffleAnswer) {
		const asked = ui.shuffleMemory;
		ui.shuffleMemory = null;
		asked?.answer(a);
	}
</script>

<Dialog.Root bind:open={() => !!ui.shuffleMemory, (open) => !open && answer(null)}>
	<Dialog.Content class="sm:max-w-md">
		<Dialog.Header>
			<Dialog.Title>{t('discover.shuffle.title')}</Dialog.Title>
			<Dialog.Description>
				{#if ui.shuffleMemory}
					{ui.shuffleMemory.total === undefined
						? t('discover.shuffle.message_open', { heard: ui.shuffleMemory.heard })
						: t('discover.shuffle.message', {
								heard: ui.shuffleMemory.heard,
								total: ui.shuffleMemory.total
							})}
				{/if}
			</Dialog.Description>
		</Dialog.Header>
		<Dialog.Footer>
			<Button variant="outline" onclick={() => answer('restart')}>
				{t('discover.shuffle.restart')}
			</Button>
			<Button onclick={() => answer('continue')}>{t('discover.shuffle.continue')}</Button>
		</Dialog.Footer>
	</Dialog.Content>
</Dialog.Root>
