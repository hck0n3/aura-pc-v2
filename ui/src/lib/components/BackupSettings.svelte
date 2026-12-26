<script lang="ts">
	// Settings ▸ Data ▸ Backup: a copy on request, putting one back, and the automatic one.
	import { onMount, type Snippet } from 'svelte';
	import { open as pick, save as pickSave } from '@tauri-apps/plugin-dialog';
	import { Button } from '$lib/components/ui/button';
	import { Switch } from '$lib/components/ui/switch';
	import * as AlertDialog from '$lib/components/ui/alert-dialog';
	import * as Select from '$lib/components/ui/select';
	import BackupChoice from '$lib/components/BackupChoice.svelte';
	import * as api from '$lib/api';
	import { autoBackup, backupError, restoreBackup, saveBackup } from '$lib/backup.svelte';
	import { isGuest } from '$lib/guest';
	import { currentLocale, t } from '$lib/i18n.svelte';
	import { tagOf } from '$lib/stats';
	import { toast } from '$lib/player.svelte';

	/** `row` is the dialog's own, so these look like every other setting. */
	let {
		row
	}: {
		row: Snippet<
			[{ title: string; desc?: string; control?: Snippet; below?: Snippet; tall?: boolean }]
		>;
	} = $props();

	let status = $state<api.BackupStatus | null>(null);
	let busy = $state(false);
	/** Asking what goes in the copy. */
	let choosing = $state(false);
	/** The copy chosen to restore, waiting for a yes. */
	let chosen = $state<{ path: string; summary: api.BackupSummary } | null>(null);

	onMount(() => {
		api.backupStatus().then((s) => (status = s)).catch(() => {});
	});

	const date = (secs: number) =>
		new Date(secs * 1000).toLocaleString(tagOf(currentLocale.id), {
			dateStyle: 'long',
			timeStyle: 'short'
		});

	const lastText = $derived.by(() => {
		if (!status) return '';
		const last = status.lastAt ? date(status.lastAt) : null;
		if (status.outcome && status.outcome !== 'ok')
			return t(`settings.backup.outcome.${status.outcome}`, { date: last ?? '' });
		return last ? t('settings.backup.last', { date: last }) : t('settings.backup.never');
	});

	async function run(what: () => Promise<void>) {
		busy = true;
		try {
			await what();
		} catch (e) {
			toast.error(backupError(e));
		} finally {
			busy = false;
		}
	}

	const filters = () => [{ name: t('settings.backup.file_filter'), extensions: ['backup'] }];

	const saveCopy = (choice: api.BackupChoice | null) =>
		run(async () => {
			const day = new Date().toLocaleDateString('sv'); // 2026-12-24, in local time
			const defaultPath = choice
				? `${t('settings.backup.part_file', { date: day })}.backup`
				: `Aura ${day}.backup`;
			const path = await pickSave({ defaultPath, filters: filters() });
			if (!path) return;
			const s = await saveBackup(path, choice);
			choosing = false;
			toast.success(
				choice
					? t('settings.backup.saved_part')
					: t('settings.backup.saved', { playlists: s.playlists, songs: s.songs })
			);
		});

	const chooseCopy = () =>
		run(async () => {
			// `json` is the smaller export of Aura for Android.
			const [{ name, extensions }] = filters();
			const path = await pick({
				multiple: false,
				filters: [{ name, extensions: [...extensions, 'json'] }]
			});
			if (typeof path === 'string') chosen = { path, summary: await api.backupInspect(path) };
		});

	const restore = () => {
		const path = chosen?.path;
		if (path) run(() => restoreBackup(path));
	};

	const setAuto = (on: boolean, weekly: boolean, folder: string | null) =>
		run(async () => {
			status = await api.backupSetAuto(on, weekly, folder);
			if (on && folder) status = await autoBackup();
		});

	async function chooseFolder(): Promise<string | null> {
		const picked = await pick({ directory: true, multiple: false });
		return typeof picked === 'string' ? picked : null;
	}

	async function toggle(on: boolean) {
		if (!status) return;
		// Without a folder there is nowhere to write, so turning it on asks for one.
		const folder = status.folder ?? (on ? await chooseFolder() : null);
		await setAuto(on && !!folder, status.weekly, folder);
	}

	async function changeFolder() {
		const folder = await chooseFolder();
		if (folder && status) await setAuto(status.enabled, status.weekly, folder);
	}

	/** The parts of the chosen copy, in words. */
	const partNames = $derived(
		new Intl.ListFormat(tagOf(currentLocale.id), { type: 'conjunction' }).format(
			chosen?.summary.parts.map((p) => t(`settings.backup.parts.${p}`)) ?? []
		)
	);

	const often = $derived(status?.weekly === false ? 'daily' : 'weekly');
</script>

{#snippet saveButton()}
	<Button variant="outline" size="sm" disabled={busy} onclick={() => (choosing = true)}>
		{t('settings.backup.save_button')}
	</Button>
{/snippet}
{#snippet restoreButton()}
	<Button variant="outline" size="sm" disabled={busy} onclick={chooseCopy}>
		{t('settings.backup.restore_button')}
	</Button>
{/snippet}
{#snippet autoSwitch()}
	<Switch
		checked={!!status?.enabled}
		disabled={busy || !status}
		onCheckedChange={toggle}
		aria-label={t('settings.backup.auto')}
	/>
{/snippet}
{#snippet autoStatus()}
	<div class="flex items-center justify-between gap-6">
		<p class="text-xs text-muted-foreground" aria-live="polite">{lastText}</p>
		<Button
			variant="outline"
			size="sm"
			disabled={busy}
			onclick={() => run(async () => void (status = await autoBackup(true)))}
		>
			{t('settings.backup.now')}
		</Button>
	</div>
{/snippet}
{#snippet oftenPicker()}
	<Select.Root
		type="single"
		value={often}
		onValueChange={(v) => setAuto(true, v === 'weekly', status?.folder ?? null)}
	>
		<Select.Trigger size="sm" aria-label={t('settings.backup.how_often')}>
			{t(`settings.backup.${often}`)}
		</Select.Trigger>
		<Select.Content>
			<Select.Item value="daily">{t('settings.backup.daily')}</Select.Item>
			<Select.Item value="weekly">{t('settings.backup.weekly')}</Select.Item>
		</Select.Content>
	</Select.Root>
{/snippet}
{#snippet folderButton()}
	<Button variant="outline" size="sm" disabled={busy} onclick={changeFolder}>
		{t('settings.backup.change_folder')}
	</Button>
{/snippet}

<section class="mb-7 last:mb-1">
	<h3 class="mb-2 px-1 text-[11px] font-semibold uppercase tracking-[0.08em] text-muted-foreground">
		{t('settings.sections.backup')}
	</h3>
	<div
		data-settings-card
		class="divide-y divide-border/60 overflow-hidden rounded-xl border bg-card"
	>
		{@render row({
			title: t('settings.backup.save'),
			desc: t('settings.backup.save_hint'),
			control: saveButton,
			tall: true
		})}
		{@render row({
			title: t('settings.backup.restore'),
			desc: isGuest ? t('guest.not_available') : t('settings.backup.restore_hint'),
			control: isGuest ? undefined : restoreButton,
			tall: true
		})}
		{@render row({
			title: t('settings.backup.auto'),
			desc: isGuest ? t('guest.not_available') : t('settings.backup.auto_hint'),
			control: isGuest ? undefined : autoSwitch,
			below: status?.enabled ? autoStatus : undefined,
			tall: true
		})}
		{#if status?.enabled}
			{@render row({ title: t('settings.backup.how_often'), control: oftenPicker })}
			{@render row({
				title: t('settings.backup.folder'),
				desc: status.folder ?? t('settings.backup.folder_none'),
				control: folderButton
			})}
		{/if}
	</div>
</section>

<BackupChoice bind:open={choosing} {busy} onsave={saveCopy} />

<AlertDialog.Root bind:open={() => !!chosen, (v) => !v && (chosen = null)}>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>
				{t(
					chosen?.summary.parts.length
						? 'settings.backup.confirm_part_title'
						: 'settings.backup.confirm_title'
				)}
			</AlertDialog.Title>
			<AlertDialog.Description>
				{#if chosen?.summary.android}
					{t('settings.backup.confirm_android_desc', {
						date: date(chosen.summary.createdAt),
						parts: partNames
					})}
				{:else if chosen?.summary.parts.length}
					{t('settings.backup.confirm_part_desc', {
						date: date(chosen.summary.createdAt),
						parts: partNames
					})}
				{:else if chosen}
					{t('settings.backup.confirm_desc', {
						date: date(chosen.summary.createdAt),
						playlists: chosen.summary.playlists,
						songs: chosen.summary.songs,
						listens: chosen.summary.listens
					})}
				{/if}
			</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{t('common.cancel')}</AlertDialog.Cancel>
			<AlertDialog.Action onclick={restore}>
				{t(
					chosen?.summary.parts.length
						? 'settings.backup.confirm_part'
						: 'settings.backup.confirm'
				)}
			</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
