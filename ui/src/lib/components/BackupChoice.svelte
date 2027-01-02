<script lang="ts">
	// What goes in a copy: the parts, and which playlists. All of it to begin with, so a whole copy is
	// one click away.
	import { slide } from 'svelte/transition';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { ArrowDown01Icon } from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import { Checkbox } from '$lib/components/ui/checkbox';
	import * as Dialog from '$lib/components/ui/dialog';
	import * as api from '$lib/api';
	import { backupError } from '$lib/backup.svelte';
	import { currentLocale, t } from '$lib/i18n.svelte';
	import { toast } from '$lib/player.svelte';
	import { tagOf } from '$lib/stats';

	let {
		open = $bindable(false),
		busy,
		onsave
	}: {
		open?: boolean;
		busy: boolean;
		/** `null`: everything. */
		onsave: (choice: api.BackupChoice | null) => void;
	} = $props();

	let contents = $state.raw<api.BackupContents | null>(null);
	let parts = $state<Record<api.BackupPart, boolean>>(all());
	let playlists = $state<Record<number, boolean>>({});
	let expanded = $state(false);

	function all() {
		return Object.fromEntries(api.BACKUP_PARTS.map((p) => [p, true])) as Record<
			api.BackupPart,
			boolean
		>;
	}

	$effect(() => {
		if (!open) return;
		contents = null;
		parts = all();
		expanded = false;
		api.backupContents().then(
			(c) => {
				playlists = Object.fromEntries(c.playlists.map((p) => [p.id, true]));
				contents = c;
			},
			(e) => {
				open = false;
				toast.error(backupError(e));
			}
		);
	});

	const lists = $derived(contents?.playlists ?? []);
	const picked = $derived(lists.filter((p) => playlists[p.id]));
	/** Only some of the playlists. */
	const some = $derived(parts.playlists && picked.length < lists.length);
	const chosen = $derived(api.BACKUP_PARTS.filter((p) => parts[p]));
	const whole = $derived(
		chosen.length === api.BACKUP_PARTS.length && !some
	);

	const num = $derived(new Intl.NumberFormat(tagOf(currentLocale.id)));
	function amount(part: api.BackupPart): string {
		if (!contents || part === 'taste' || part === 'settings') return '';
		if (part !== 'playlists') return num.format(contents[part]);
		const [count, total] = [parts.playlists ? picked.length : 0, lists.length];
		return count === total
			? num.format(total)
			: t('settings.backup.some_of', { count: num.format(count), total: num.format(total) });
	}

	function togglePart(part: api.BackupPart, on: boolean) {
		parts[part] = on;
		if (part === 'playlists') for (const p of lists) playlists[p.id] = on;
	}
	function togglePlaylist(id: number, on: boolean) {
		playlists[id] = on;
		parts.playlists = lists.some((p) => playlists[p.id]);
	}

	const save = () =>
		onsave(whole ? null : { parts: chosen, playlists: picked.map((p) => p.id) });
</script>

<Dialog.Root bind:open>
	<Dialog.Content class="flex max-h-[min(90vh,44rem)] flex-col gap-4 sm:max-w-lg">
		<Dialog.Header>
			<Dialog.Title>{t('settings.backup.choose_title')}</Dialog.Title>
			<Dialog.Description>{t('settings.backup.choose_desc')}</Dialog.Description>
		</Dialog.Header>

		<div class="min-h-0 divide-y divide-border/60 overflow-y-auto rounded-xl border bg-card">
			{#each api.BACKUP_PARTS as part (part)}
				<div>
					<div class="flex items-center gap-3 px-4 py-3">
						<label class="flex min-w-0 flex-1 cursor-pointer items-center gap-3">
							<Checkbox
								checked={parts[part] && !(part === 'playlists' && some)}
								indeterminate={part === 'playlists' && some}
								onCheckedChange={(on) => togglePart(part, on)}
							/>
							<span class="min-w-0">
								<span class="block text-sm font-medium">{t(`settings.backup.parts.${part}`)}</span>
								{#if part === 'shuffle' || part === 'taste' || part === 'settings'}
									<span class="block text-xs text-muted-foreground">
										{t(`settings.backup.${part}_hint`)}
									</span>
								{/if}
							</span>
						</label>
						<span class="shrink-0 text-xs tabular-nums text-muted-foreground">{amount(part)}</span>
						{#if part === 'playlists' && lists.length}
							<Button
								variant="ghost"
								size="icon-sm"
								aria-label={t('settings.backup.show_playlists')}
								aria-expanded={expanded}
								onclick={() => (expanded = !expanded)}
							>
								<HugeiconsIcon
									icon={ArrowDown01Icon}
									class="size-4 transition-transform {expanded ? 'rotate-180' : ''}"
								/>
							</Button>
						{/if}
					</div>
					{#if part === 'playlists' && contents}
						{#if !lists.length}
							<p class="px-4 pb-3 pl-11 text-xs text-muted-foreground">
								{t('settings.backup.no_playlists')}
							</p>
						{:else if expanded}
							<ul transition:slide={{ duration: 150 }} class="max-h-52 overflow-y-auto pb-2">
								{#each lists as p (p.id)}
									<li>
										<label
											class="flex cursor-pointer items-center gap-3 py-1.5 pl-11 pr-4 hover:bg-muted/50"
										>
											<Checkbox
												checked={!!playlists[p.id]}
												onCheckedChange={(on) => togglePlaylist(p.id, on)}
											/>
											<span class="min-w-0 flex-1 wrap-anywhere text-sm">{p.title}</span>
											<span class="text-xs tabular-nums text-muted-foreground">
												{num.format(p.songs)}
											</span>
										</label>
									</li>
								{/each}
							</ul>
						{/if}
					{/if}
				</div>
			{/each}
		</div>

		<p class="text-xs text-muted-foreground" aria-live="polite">
			{t(whole ? 'settings.backup.whole_note' : 'settings.backup.part_note')}
		</p>
		<Dialog.Footer>
			<Button variant="outline" onclick={() => (open = false)}>{t('common.cancel')}</Button>
			<Button disabled={busy || !contents || !chosen.length} onclick={save}>
				{t('settings.backup.save_button')}
			</Button>
		</Dialog.Footer>
	</Dialog.Content>
</Dialog.Root>
