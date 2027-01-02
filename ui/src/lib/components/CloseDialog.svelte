<!-- ✕ on the window: minimize Aura or close it (closing.rs). -->
<script lang="ts">
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Cancel01Icon, MinusSignIcon } from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import { toast } from '$lib/player.svelte';
	import * as Dialog from '$lib/components/ui/dialog';
	import { Checkbox } from '$lib/components/ui/checkbox';
	import { t } from '$lib/i18n.svelte';

	let open = $state(false);
	let remember = $state(false);

	onMount(() => {
		const un = api.onCloseAsked(() => {
			if (!open) remember = false;
			open = true;
			void api.closeQuestionShown();
		});
		return () => un.then((u) => u());
	});

	function answer(quit: boolean) {
		open = false;
		api.answerClose(quit, remember).catch((e) => toast.error(String(e)));
	}
</script>

{#snippet choice(quit: boolean, icon: typeof MinusSignIcon, title: string, desc: string)}
	<button
		type="button"
		class="flex w-full cursor-pointer items-center gap-4 rounded-3xl bg-foreground/5 p-4 text-left ring-1 ring-foreground/10 transition-colors outline-none hover:bg-foreground/10 focus-visible:ring-2 focus-visible:ring-ring"
		onclick={() => answer(quit)}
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

<Dialog.Root bind:open>
	<Dialog.Content stacked class="sm:max-w-md">
		<Dialog.Header>
			<Dialog.Title>{t('closing.title')}</Dialog.Title>
		</Dialog.Header>
		<div class="flex flex-col gap-3">
			{@render choice(false, MinusSignIcon, t('closing.minimize'), t('closing.minimize_desc'))}
			{@render choice(true, Cancel01Icon, t('closing.quit'), t('closing.quit_desc'))}
		</div>
		<label class="flex cursor-pointer items-center gap-3">
			<Checkbox bind:checked={remember} />
			{t('closing.remember')}
		</label>
	</Dialog.Content>
</Dialog.Root>
