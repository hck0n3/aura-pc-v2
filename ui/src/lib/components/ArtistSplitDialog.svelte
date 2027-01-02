<script lang="ts">
	// What separates the artists of one song in the tags of the user's own files, and the names it
	// must leave whole. The same for this computer and for the cloud.
	import * as api from '$lib/api';
	import { Button } from '$lib/components/ui/button';
	import { Checkbox } from '$lib/components/ui/checkbox';
	import * as Dialog from '$lib/components/ui/dialog';
	import { Textarea } from '$lib/components/ui/textarea';
	import { t } from '$lib/i18n.svelte';
	import { toast } from '$lib/player.svelte';

	let { open = $bindable(false) }: { open?: boolean } = $props();
	let split = $state<api.ArtistSplit | null>(null);
	let names = $state('');
	let busy = $state(false);
	$effect(() => {
		if (!open) return;
		api.artistSplit()
			.then((s) => {
				split = s;
				names = s.names.join('\n');
			})
			.catch((e) => toast.error(String(e)));
	});
	async function save() {
		if (!split) return;
		busy = true;
		try {
			await api.setArtistSplit({
				separators: split.separators.filter((s) => s.on).map((s) => s.key),
				names: names
					.split('\n')
					.map((n) => n.trim())
					.filter(Boolean)
			});
			open = false;
		} catch (e) {
			toast.error(String(e));
		} finally {
			busy = false;
		}
	}
</script>

<Dialog.Root bind:open>
	<Dialog.Content class="max-h-[85vh] grid-cols-[minmax(0,1fr)] overflow-y-auto">
		<Dialog.Header>
			<Dialog.Title>{t('own.split')}</Dialog.Title>
			<Dialog.Description>{t('own.split_hint')}</Dialog.Description>
		</Dialog.Header>
		{#if split}
			<div class="grid grid-cols-2 gap-1">
				{#each split.separators as s (s.key)}
					<label class="flex cursor-pointer items-center gap-3 rounded-lg px-2 py-2 hover:bg-accent/10">
						<Checkbox bind:checked={s.on} />
						<span class="text-sm">{s.label}</span>
					</label>
				{/each}
			</div>
			<p class="text-xs text-muted-foreground">{t('own.split_amp')}</p>
			<label class="block">
				<span class="mb-2 block text-sm font-semibold">{t('own.one_act')}</span>
				<Textarea bind:value={names} rows={4} placeholder={t('own.one_act_hint')} />
			</label>
			<p class="text-xs text-muted-foreground">
				{t('own.one_act_included', { names: split.included.join(', ') })}
			</p>
		{/if}
		<Dialog.Footer>
			<Button variant="outline" onclick={() => (open = false)}>{t('common.cancel')}</Button>
			<Button disabled={busy || !split} onclick={save}>{t('own.save')}</Button>
		</Dialog.Footer>
	</Dialog.Content>
</Dialog.Root>
