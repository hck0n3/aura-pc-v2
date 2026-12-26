<script lang="ts">
	// The Library page's Cloud tab: the user's own music in OneDrive and Dropbox, played from there
	// without downloading it. The accounts on top, what is in them below.
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		ArrowRight01Icon,
		CloudIcon,
		DropboxIcon,
		Folder01Icon,
		RefreshIcon
	} from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import { Checkbox } from '$lib/components/ui/checkbox';
	import * as AlertDialog from '$lib/components/ui/alert-dialog';
	import * as Dialog from '$lib/components/ui/dialog';
	import AuraLoader from './AuraLoader.svelte';
	import MusicCollection from './MusicCollection.svelte';
	import * as api from '$lib/api';
	import {
		CLOUD_NAMES,
		cloud,
		cloudError,
		connectCloud,
		disconnectCloud,
		loadCloud,
		setCloudFolders,
		syncCloud
	} from '$lib/cloud.svelte';
	import { t } from '$lib/i18n.svelte';

	onMount(() => {
		loadCloud();
	});

	const status = $derived(cloud.status);
	const usable = $derived(
		!!status?.accounts.some((a) => a.connected && !a.reconnect && a.folders.length)
	);

	function describe(a: api.CloudAccount): string {
		if (status?.login?.provider === a.provider) {
			const { step, percent } = status.login;
			return t(`cloud.${step}`, { percent });
		}
		if (!a.connected) return t('cloud.not_connected');
		if (a.reconnect) return t('cloud.needs_reconnect');
		if (!a.folders.length) return t('cloud.no_folders');
		if (a.folders.includes('')) return t('cloud.whole');
		return a.folders.length === 1
			? t('cloud.folder_one')
			: t('cloud.folder_count', { count: a.folders.length });
	}

	const progress = $derived.by(() => {
		const p = status?.indexing;
		if (!p) return '';
		return p.toRead
			? t('cloud.reading', { done: p.read, total: p.toRead })
			: t('cloud.listing', { songs: p.songs, folders: p.folders });
	});

	async function connect(a: api.CloudAccount) {
		if ((await connectCloud(a.provider)) && !a.folders.length) openPicker(a.provider, []);
	}

	let leaving = $state<api.CloudProvider | null>(null);

	// --- choosing folders ------------------------------------------------------------------------

	let picking = $state<api.CloudProvider | null>(null);
	let picked = $state<string[]>([]);
	let path = $state('');
	let folders = $state<{ name: string; path: string }[]>([]);
	let browsing = $state(false);
	let failed = $state('');

	const crumbs = $derived(
		path ? path.split('/').map((name, i, all) => ({ name, path: all.slice(0, i + 1).join('/') })) : []
	);
	/** Ticked itself, or inside a folder that is. */
	const covered = (p: string) =>
		picked.some((f) => f === '' || p === f || p.startsWith(`${f}/`));

	function openPicker(provider: api.CloudProvider, now: string[]) {
		picking = provider;
		picked = [...now];
		browse('');
	}

	async function browse(to: string) {
		if (!picking) return;
		path = to;
		folders = [];
		failed = '';
		browsing = true;
		try {
			const found = await api.cloudBrowse(picking, to);
			if (path === to) folders = found; // they may have moved on meanwhile
		} catch (e) {
			if (path === to) failed = cloudError(e);
		} finally {
			if (path === to) browsing = false;
		}
	}

	function tick(p: string, on: boolean) {
		// What is inside a ticked folder comes with it.
		picked = on
			? [...picked.filter((f) => p !== '' && !f.startsWith(`${p}/`)), p]
			: picked.filter((f) => f !== p);
	}

	function savePicked() {
		if (picking) setCloudFolders(picking, $state.snapshot(picked));
		picking = null;
	}
</script>

{#snippet choice(p: string, name: string)}
	<label class="flex min-w-0 flex-1 cursor-pointer items-center gap-3 px-2 py-2">
		<Checkbox
			checked={covered(p)}
			disabled={covered(p) && !picked.includes(p)}
			onCheckedChange={(v) => tick(p, !!v)}
		/>
		<HugeiconsIcon
			icon={p ? Folder01Icon : CloudIcon}
			class="h-4 w-4 shrink-0 text-muted-foreground"
		/>
		<span class="wrap-anywhere text-sm">{name}</span>
	</label>
{/snippet}

<div class="flex flex-col gap-5">
	<div class="rounded-xl border bg-card/40 p-4">
		<div class="mb-3 flex items-center justify-between gap-3">
			<div class="min-w-0">
				<div class="flex items-center gap-2 font-medium">
					<HugeiconsIcon icon={CloudIcon} class="h-4 w-4" /> {t('cloud.title')}
				</div>
				<p class="mt-0.5 max-w-prose text-xs text-muted-foreground">{t('cloud.hint')}</p>
			</div>
			{#if usable}
				<Button
					variant="ghost"
					size="sm"
					class="shrink-0 gap-2"
					disabled={!!status?.indexing}
					onclick={syncCloud}
				>
					<HugeiconsIcon icon={RefreshIcon} class="h-4 w-4" /> {t('cloud.sync')}
				</Button>
			{/if}
		</div>
		<ul class="flex flex-col gap-1">
			{#each status?.accounts ?? [] as a (a.provider)}
				{@const signing = status?.login?.provider === a.provider}
				<li class="flex items-center justify-between gap-3 rounded-lg px-2 py-2">
					<div class="flex min-w-0 items-center gap-3">
						<HugeiconsIcon
							icon={a.provider === 'dropbox' ? DropboxIcon : CloudIcon}
							class="h-5 w-5 shrink-0 {a.connected ? 'text-primary' : 'text-muted-foreground'}"
						/>
						<div class="min-w-0">
							<div class="text-sm font-medium">{CLOUD_NAMES[a.provider]}</div>
							<div
								class="text-xs {a.reconnect && !signing ? 'text-destructive' : 'text-muted-foreground'}"
								aria-live="polite"
							>
								{describe(a)}
							</div>
						</div>
					</div>
					<div class="flex shrink-0 gap-2">
						{#if signing}
							<Button variant="outline" size="sm" onclick={() => api.cloudCancel()}>
								{t('common.cancel')}
							</Button>
						{:else}
							{#if a.connected}
								<Button variant="ghost" size="sm" onclick={() => (leaving = a.provider)}>
									{t('cloud.disconnect')}
								</Button>
							{/if}
							{#if a.connected && !a.reconnect}
								<Button
									variant={a.folders.length ? 'outline' : 'default'}
									size="sm"
									onclick={() => openPicker(a.provider, a.folders)}
								>
									{t('cloud.folders')}
								</Button>
							{:else}
								<Button size="sm" disabled={!!status?.login} onclick={() => connect(a)}>
									{a.connected ? t('cloud.reconnect') : t('cloud.connect')}
								</Button>
							{/if}
						{/if}
					</div>
				</li>
			{/each}
		</ul>
		{#if status?.indexing}
			<p class="mt-2 flex items-center gap-2 px-2 text-xs text-muted-foreground" aria-live="polite">
				<AuraLoader class="h-4 w-4" />
				{progress}
			</p>
		{:else if status?.pending}
			<p class="mt-2 px-2 text-xs text-muted-foreground">
				{t('cloud.pending', { count: status.pending })}
			</p>
		{/if}
	</div>

	{#if cloud.songs.length}
		<MusicCollection
			songs={cloud.songs}
			albums={cloud.albums}
			artists={cloud.artists}
			source={t('cloud.tab')}
			nothing={(query) => t('cloud.nothing_matches', { query })}
		/>
	{:else if usable && status && !status.indexing && status.indexedAt}
		<p class="text-sm text-muted-foreground">{t('cloud.empty')}</p>
	{/if}
</div>

<Dialog.Root bind:open={() => !!picking, (v) => !v && (picking = null)}>
	<Dialog.Content class="grid-cols-[minmax(0,1fr)] sm:max-w-lg">
		<Dialog.Header>
			<Dialog.Title>
				{t('cloud.picker_title', { name: picking ? CLOUD_NAMES[picking] : '' })}
			</Dialog.Title>
			<Dialog.Description>{t('cloud.picker_desc')}</Dialog.Description>
		</Dialog.Header>
		<nav class="flex flex-wrap items-center gap-1 text-xs text-muted-foreground">
			<button class="cursor-pointer hover:text-foreground" onclick={() => browse('')}>
				{t('cloud.home')}
			</button>
			{#each crumbs as c (c.path)}
				<HugeiconsIcon icon={ArrowRight01Icon} class="h-3 w-3" />
				<button class="cursor-pointer hover:text-foreground" onclick={() => browse(c.path)}>
					{c.name}
				</button>
			{/each}
		</nav>
		<div class="h-[42vh] overflow-y-auto rounded-2xl border p-1">
			{#if !path}
				{@render choice('', t('cloud.whole'))}
			{/if}
			{#if browsing}
				<div class="flex justify-center p-6"><AuraLoader class="h-6 w-6" /></div>
			{:else if failed}
				<p class="p-4 text-sm text-destructive">{failed}</p>
			{:else}
				{#each folders as f (f.path)}
					<div class="flex items-center rounded-lg transition-colors hover:bg-accent/10">
						{@render choice(f.path, f.name)}
						<Button
							variant="ghost"
							size="icon-sm"
							aria-label={t('cloud.open_folder', { name: f.name })}
							onclick={() => browse(f.path)}
						>
							<HugeiconsIcon icon={ArrowRight01Icon} class="h-4 w-4" />
						</Button>
					</div>
				{:else}
					<p class="p-4 text-sm text-muted-foreground">{t('cloud.picker_empty')}</p>
				{/each}
			{/if}
		</div>
		<Dialog.Footer>
			<Button variant="outline" onclick={() => (picking = null)}>{t('common.cancel')}</Button>
			<Button disabled={!picked.length} onclick={savePicked}>{t('cloud.save')}</Button>
		</Dialog.Footer>
	</Dialog.Content>
</Dialog.Root>

<AlertDialog.Root bind:open={() => !!leaving, (v) => !v && (leaving = null)}>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>
				{t('cloud.disconnect_title', { name: leaving ? CLOUD_NAMES[leaving] : '' })}
			</AlertDialog.Title>
			<AlertDialog.Description>{t('cloud.disconnect_desc')}</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{t('common.cancel')}</AlertDialog.Cancel>
			<AlertDialog.Action onclick={() => leaving && disconnectCloud(leaving)}>
				{t('cloud.disconnect')}
			</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
