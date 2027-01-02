<script lang="ts">
	// "Edit with AI" on a playlist you own: say what to change, look at what would change, apply it.
	// Nothing is written until Apply.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { AiMagicIcon, MinusSignIcon, PlusSignIcon } from '@hugeicons/core-free-icons';
	import * as Dialog from '$lib/components/ui/dialog';
	import { Button } from '$lib/components/ui/button';
	import * as api from '$lib/api';
	import type { SongItem } from '$lib/api';
	import { t } from '$lib/i18n.svelte';

	let {
		open = $bindable(false),
		songs,
		apply
	}: {
		open: boolean;
		/** Every song of the playlist, once they are all loaded. */
		songs: () => Promise<SongItem[]>;
		/** Answers whether the playlist changed. */
		apply: (remove: SongItem[], add: SongItem[]) => Promise<boolean>;
	} = $props();

	/** Songs the AI is given (`MAX_READ` in ai_edit.rs). */
	const READS = 200;

	let wish = $state('');
	let busy = $state(false);
	let error = $state<string | null>(null);
	let read = $state(0);
	let plan = $state.raw<{ remove: SongItem[]; add: SongItem[]; skipped: number } | null>(null);
	// Bumped by every ask and by closing: an answer to an older one is dropped.
	let turn = 0;

	$effect(() => {
		if (!open) return;
		wish = '';
		plan = null;
		error = null;
		busy = false;
		return () => void turn++;
	});

	async function ask() {
		const said = wish.trim();
		if (busy || !said) return;
		const mine = ++turn;
		busy = true;
		error = null;
		try {
			const list = await songs();
			if (mine !== turn) return;
			read = list.length;
			const answer = await api.planPlaylistEdit(list, said);
			if (mine !== turn) return;
			plan = {
				remove: answer.remove.flatMap((i) => (list[i] ? [list[i]] : [])),
				add: answer.add,
				skipped: answer.skipped
			};
		} catch (e) {
			if (mine === turn)
				error = e === 'busy' || e === 'unclear' ? t(`discover.ai.${e}`) : String(e);
		} finally {
			if (mine === turn) busy = false;
		}
	}

	async function accept() {
		if (busy || !plan) return;
		busy = true;
		const done = await apply(plan.remove, plan.add);
		busy = false;
		if (done) open = false;
	}
</script>

{#snippet block(title: string, rows: SongItem[], adds: boolean)}
	{#if rows.length}
		<h3 class="mt-3 mb-1 text-sm font-semibold first:mt-0">{title}</h3>
		<ul>
			{#each rows as song, i (`${song.video_id}:${i}`)}
				<li class="flex items-center gap-2 py-1 text-sm">
					<span class="shrink-0 {adds ? 'text-primary' : 'text-destructive'}">
						<HugeiconsIcon icon={adds ? PlusSignIcon : MinusSignIcon} class="h-3.5 w-3.5" />
					</span>
					<span class="min-w-0 truncate">
						{song.title}
						<span class="text-muted-foreground">· {song.artists}</span>
					</span>
				</li>
			{/each}
		</ul>
	{/if}
{/snippet}

<!-- Not closed while the changes are being written: its answer would have nowhere to show. -->
<Dialog.Root bind:open={() => open, (v) => (v || !(busy && plan)) && (open = v)}>
	<Dialog.Content class="sm:max-w-lg">
		<Dialog.Header>
			<Dialog.Title class="flex items-center gap-2">
				<HugeiconsIcon icon={AiMagicIcon} class="h-5 w-5 text-primary" />
				{t('discover.ai.name')}
			</Dialog.Title>
			<Dialog.Description>{t('discover.ai.desc')}</Dialog.Description>
		</Dialog.Header>
		{#if plan}
			<div class="max-h-80 min-w-0 overflow-y-auto">
				{@render block(
					plan.remove.length === 1
						? t('discover.ai.removes_one')
						: t('discover.ai.removes', { count: plan.remove.length }),
					plan.remove,
					false
				)}
				{@render block(
					plan.add.length === 1
						? t('discover.ai.adds_one')
						: t('discover.ai.adds', { count: plan.add.length }),
					plan.add,
					true
				)}
			</div>
			{#if plan.skipped}
				<p class="text-xs text-muted-foreground">
					{plan.skipped === 1
						? t('discover.ai.skipped_one')
						: t('discover.ai.skipped', { count: plan.skipped })}
				</p>
			{/if}
			{#if read > READS}
				<p class="text-xs text-muted-foreground">{t('discover.ai.first', { count: READS })}</p>
			{/if}
			<Dialog.Footer>
				<Button variant="outline" disabled={busy} onclick={() => (plan = null)}>
					{t('discover.ai.back')}
				</Button>
				<Button disabled={busy} onclick={accept}>
					{busy ? t('common.loading') : t('discover.ai.apply')}
				</Button>
			</Dialog.Footer>
		{:else}
			<form
				class="flex flex-col gap-3"
				onsubmit={(e) => {
					e.preventDefault();
					ask();
				}}
			>
				<textarea
					bind:value={wish}
					rows="3"
					maxlength="500"
					disabled={busy}
					placeholder={t('discover.ai.placeholder')}
					aria-label={t('discover.ai.desc')}
					class="w-full resize-none rounded-2xl border border-input bg-input/30 px-3 py-2 text-sm outline-none transition-colors placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50"
					onkeydown={(e) => {
						if (e.key !== 'Enter' || e.shiftKey || e.isComposing) return;
						e.preventDefault();
						ask();
					}}
				></textarea>
				<div class="flex flex-wrap gap-2">
					{#each ['example_1', 'example_2', 'example_3'] as const as example (example)}
						<Button
							type="button"
							variant="outline"
							size="xs"
							class="rounded-full"
							disabled={busy}
							onclick={() => (wish = t(`discover.ai.${example}`))}
						>
							{t(`discover.ai.${example}`)}
						</Button>
					{/each}
				</div>
				{#if error}<p class="text-sm text-destructive" role="alert">{error}</p>{/if}
				<Dialog.Footer>
					<Button type="button" variant="outline" onclick={() => (open = false)}>
						{t('common.cancel')}
					</Button>
					<Button type="submit" disabled={busy || !wish.trim()}>
						{busy ? t('discover.ai.thinking') : t('discover.ai.ask')}
					</Button>
				</Dialog.Footer>
			</form>
		{/if}
	</Dialog.Content>
</Dialog.Root>
