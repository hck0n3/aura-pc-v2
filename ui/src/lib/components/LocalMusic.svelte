<script lang="ts">
	// The Library page's Local tab: music that lives on this machine. Works signed out and offline,
	// because nothing here goes near YouTube (Rust `local.rs`). Albums open the normal album page
	// and songs play through the normal queue, so everything past this component is shared.
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { open } from '@tauri-apps/plugin-dialog';
	import {
		Add01Icon,
		Delete02Icon,
		DriveIcon,
		RefreshIcon
	} from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import MediaCardSkeleton from './MediaCardSkeleton.svelte';
	import ErrorState from './ErrorState.svelte';
	import MusicCollection from './MusicCollection.svelte';
	import { t } from '$lib/i18n.svelte';
	import {
		addLocalFolder,
		local,
		removeLocalFolder,
		scanLocal,
		toast
	} from '$lib/player.svelte';

	// Files come and go while the app runs, so the tab rescans when you open it (a no-op scan is a
	// stat per file). The startup scan is what keeps deleted music out of the home grid.
	onMount(() => {
		scanLocal();
	});

	async function pickFolder() {
		const picked = await open({ directory: true, multiple: false, title: t('local.pick_folder_dialog') });
		if (typeof picked === 'string') await addLocalFolder(picked);
	}

	async function forget(path: string) {
		await removeLocalFolder(path);
		toast.success(t('toasts.folder_removed'));
	}
</script>

<div class="flex flex-col gap-5">
	<!-- Folders -->
	<div class="rounded-xl border bg-card/40 p-4">
		<div class="mb-3 flex items-center justify-between gap-3">
			<div class="min-w-0">
				<div class="flex items-center gap-2 font-medium">
					<HugeiconsIcon icon={DriveIcon} class="h-4 w-4" /> {t('local.folders')}
				</div>
				<p class="mt-0.5 text-xs text-muted-foreground">{t('local.folders_hint')}</p>
			</div>
			<div class="flex shrink-0 gap-2">
				<Button
					variant="ghost"
					size="sm"
					class="gap-2"
					disabled={local.loading || !local.folders.length}
					onclick={() => scanLocal()}
				>
					<HugeiconsIcon icon={RefreshIcon} class="h-4 w-4" />
					{local.loading ? t('local.scanning') : t('local.rescan')}
				</Button>
				<Button variant="outline" size="sm" class="gap-2" onclick={pickFolder}>
					<HugeiconsIcon icon={Add01Icon} class="h-4 w-4" /> {t('local.add_folder')}
				</Button>
			</div>
		</div>
		{#if local.folders.length}
			<ul class="flex flex-col gap-1">
				{#each local.folders as folder (folder)}
					<li class="flex items-center justify-between gap-3 rounded-lg px-2 py-1.5 hover:bg-accent/10">
						<span class="truncate font-mono text-xs text-muted-foreground" title={folder}>
							{folder}
						</span>
						<button
							class="flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-full text-muted-foreground transition hover:bg-destructive/10 hover:text-destructive"
							aria-label={t('a11y.remove_folder')}
							onclick={() => forget(folder)}
						>
							<HugeiconsIcon icon={Delete02Icon} class="h-4 w-4" />
						</button>
					</li>
				{/each}
			</ul>
		{:else}
			<p class="text-sm text-muted-foreground">{t('local.no_folders')}</p>
		{/if}
	</div>

	{#if local.error}
		<ErrorState message={local.error} onRetry={() => scanLocal()} />
	{:else if local.loading && !local.scanned}
		<div class="card-grid">
			{#each Array(6) as _, i (i)}
				<MediaCardSkeleton />
			{/each}
		</div>
	{:else if local.songs.length}
		<MusicCollection
			songs={local.songs}
			albums={local.albums}
			artists={local.artists}
			source="Local music"
			nothing={(query) => t('local.nothing_matches_device', { query })}
		/>
	{:else if local.folders.length}
		<p class="text-sm text-muted-foreground">{t('local.nothing_playable')}</p>
	{/if}
</div>
