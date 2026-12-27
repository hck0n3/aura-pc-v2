<script lang="ts">
	// The Library page's Cloud tab: the user's own music in OneDrive and Dropbox, played from there
	// without downloading it, as a player of its own (`own.svelte.ts`). The accounts are cards on top.
	import { onMount } from 'svelte';
	import { goto } from '$app/navigation';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		ArrowRight01Icon,
		CloudIcon,
		Copy01Icon,
		DropboxIcon,
		Folder01Icon,
		MoreHorizontalIcon,
		PlayIcon,
		RefreshIcon,
		ShuffleIcon
	} from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import { Checkbox } from '$lib/components/ui/checkbox';
	import * as AlertDialog from '$lib/components/ui/alert-dialog';
	import * as Dialog from '$lib/components/ui/dialog';
	import * as Popover from '$lib/components/ui/popover';
	import AuraLoader from './AuraLoader.svelte';
	import AutoLists from './AutoLists.svelte';
	import OwnBrowse from './OwnBrowse.svelte';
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
	import { coverMissed } from '$lib/cover';
	import { t } from '$lib/i18n.svelte';
	import { bytes, kept, many, ownMusic, songsLine, watchOwn } from '$lib/own.svelte';
	import { thumb } from '$lib/thumb';

	onMount(() => {
		loadCloud();
		return watchOwn('cloud');
	});

	const music = ownMusic.cloud;
	const all = $derived(music.overview);
	const NAME = $derived(t('own.cloud_kicker'));
	const status = $derived(cloud.status);
	const usable = $derived(
		!!status?.accounts.some((a) => a.connected && !a.reconnect && a.folders.length)
	);

	const accounts = $derived(status?.accounts ?? []);
	const inUse = $derived(accounts.some((a) => a.connected));
	/** What is in one of them, once some of it is known. */
	const holds = (a: api.CloudAccount) => all?.roots.find((r) => r.path === `aura-${a.provider}`);
	const LOGO: Record<api.CloudProvider, string> = {
		onedrive: 'linear-gradient(135deg, #2E9BFF, #0F5FD0)',
		dropbox: '#0061FE'
	};

	/** The covers fan out from the middle one, which is on top. */
	const fan = $derived.by(() => {
		const covers = all?.covers ?? [];
		const middle = (covers.length - 1) / 2;
		return covers.map((url, i) => {
			const off = i - middle;
			return {
				url,
				z: 10 - Math.round(Math.abs(off)),
				style: `transform:translateX(calc(-50% + ${off * 4.6}rem)) translateY(${off * off * 0.32}rem) rotate(${off * 6}deg) scale(${1 - Math.abs(off) * 0.05})`
			};
		});
	});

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
			? t('cloud.reading', { done: many(p.read), total: many(p.toRead) })
			: t('cloud.listing', { songs: many(p.songs), folders: many(p.folders) });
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

<!-- The sky, up to the window's top edge (`page-wash`) and gone into the page below the covers. -->
<div class="page-wash pointer-events-none absolute right-0 top-0 -z-10 h-[36rem] overflow-hidden" aria-hidden="true">
	<div
		class="absolute inset-0"
		style="background:radial-gradient(60% 75% at 88% 0%, #5B6CFF, transparent 75%), radial-gradient(70% 85% at 46% 0%, #1496C8, transparent 72%), radial-gradient(60% 90% at 0% 0%, #14509C, transparent 75%);opacity:.85"
	></div>
	<div class="absolute inset-0 bg-gradient-to-b from-transparent from-35% to-background to-95%"></div>
</div>

{#snippet logo(a: api.CloudAccount)}
	<span
		class="flex h-11 w-11 shrink-0 items-center justify-center rounded-2xl text-white"
		style="background:{LOGO[a.provider]}"
	>
		<HugeiconsIcon icon={a.provider === 'dropbox' ? DropboxIcon : CloudIcon} class="h-6 w-6" />
	</span>
{/snippet}

<div class="flex items-center gap-8">
	<div class="min-w-0 flex-1">
		<p class="text-xs font-bold uppercase tracking-[0.16em]">{t('own.cloud_kicker')}</p>
		{#if all?.songs}
			<h2 class="mt-2 font-heading text-6xl font-black leading-none tracking-[-0.045em] xl:text-8xl">
				{all.size ? bytes(all.size) : many(all.songs)}
			</h2>
			<p class="mt-4 text-base text-foreground/90">
				{all.songs === 1 ? songsLine(1) : t('own.cloud_line', { count: many(all.songs) })}
			</p>
			<div class="mt-5 flex flex-wrap gap-2">
				<Button size="sm" class="gap-2 rounded-full" onclick={() => music.playAll(false, NAME, true)}>
					<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" /> {t('common.play_all')}
				</Button>
				<Button
					size="sm"
					variant="outline"
					class="gap-2 rounded-full bg-background/60"
					onclick={() => music.playAll(true, NAME, true)}
				>
					<HugeiconsIcon icon={ShuffleIcon} class="h-4 w-4" /> {t('common.shuffle')}
				</Button>
				<Button
					size="sm"
					variant="outline"
					class="gap-2 rounded-full bg-background/60"
					onclick={() => goto('/twice?source=cloud')}
				>
					<HugeiconsIcon icon={Copy01Icon} class="h-4 w-4" /> {t('own.twice.button')}
				</Button>
			</div>
		{:else}
			<h2 class="mt-2 font-heading text-5xl font-black leading-none tracking-[-0.04em] xl:text-6xl">
				OneDrive + Dropbox
			</h2>
			<p class="mt-4 max-w-prose text-base text-foreground/90">{t('cloud.hint')}</p>
		{/if}
	</div>
	{#if fan.length > 2}
		<div class="relative mr-24 hidden h-64 w-[34rem] shrink-0 lg:block" aria-hidden="true">
			{#each fan as c (c.url)}
				<img
					src={thumb(c.url, 480)}
					alt=""
					draggable="false"
					onerror={coverMissed}
					class="absolute left-1/2 top-2 h-56 w-56 rounded-2xl object-cover shadow-2xl"
					style="{c.style};z-index:{c.z}"
				/>
			{/each}
		</div>
	{/if}
</div>

<ul class="mt-9 flex flex-wrap gap-3">
	{#each accounts as a (a.provider)}
		{@const signing = status?.login?.provider === a.provider}
		{@const held = holds(a)}
		{@const steady = a.connected && !a.reconnect && !signing}
		<li
			class="flex min-w-72 items-center gap-4 rounded-3xl border border-foreground/15 bg-foreground/[0.07] px-5 py-4 {a.connected ||
			!inUse
				? 'flex-1'
				: ''}"
		>
			{@render logo(a)}
			<div class="min-w-0 flex-1">
				<div class="font-semibold">{CLOUD_NAMES[a.provider]}</div>
				<div
					class="text-xs {a.reconnect && !signing ? 'text-destructive' : 'text-muted-foreground'}"
					aria-live="polite"
				>
					{#if steady && a.folders.length && held}
						{songsLine(held.songs)} · {bytes(held.size)}
					{:else}
						{describe(a)}
					{/if}
				</div>
			</div>
			{#if signing}
				<Button variant="outline" size="sm" class="rounded-full" onclick={() => api.cloudCancel()}>
					{t('common.cancel')}
				</Button>
			{:else if !steady}
				<Button size="sm" class="rounded-full" disabled={!!status?.login} onclick={() => connect(a)}>
					{a.connected ? t('cloud.reconnect') : t('cloud.connect')}
				</Button>
			{:else if !a.folders.length}
				<Button size="sm" class="rounded-full" onclick={() => openPicker(a.provider, a.folders)}>
					{t('cloud.folders')}
				</Button>
			{:else if !status?.indexing && !status?.pending && status?.indexedAt}
				<span class="shrink-0 text-xs text-muted-foreground">{t('own.up_to_date')}</span>
			{/if}
			{#if a.connected && !signing}
				<Popover.Root>
					<Popover.Trigger
						aria-label="{t('common.more')}: {CLOUD_NAMES[a.provider]}"
						class="flex h-8 w-8 shrink-0 cursor-pointer items-center justify-center rounded-full hover:bg-accent/20"
					>
						<HugeiconsIcon icon={MoreHorizontalIcon} class="h-4 w-4" />
					</Popover.Trigger>
					<Popover.Content side="bottom" align="end" data-glass="menu" class="w-60 gap-0 p-2">
						{#if steady}
							<Popover.Close
								class="flex w-full cursor-pointer items-center gap-3 rounded-xl px-3 py-2 text-left hover:bg-accent/20"
								onclick={() => openPicker(a.provider, a.folders)}
							>
								<HugeiconsIcon icon={Folder01Icon} class="h-4 w-4" />
								{t('cloud.folders')}
							</Popover.Close>
							<Popover.Close
								class="flex w-full cursor-pointer items-center gap-3 rounded-xl px-3 py-2 text-left hover:bg-accent/20 disabled:opacity-50"
								disabled={!!status?.indexing || !usable}
								onclick={syncCloud}
							>
								<HugeiconsIcon icon={RefreshIcon} class="h-4 w-4" />
								{t('cloud.sync')}
							</Popover.Close>
						{/if}
						<Popover.Close
							class="flex w-full cursor-pointer items-center gap-3 rounded-xl px-3 py-2 text-left hover:bg-accent/20"
							onclick={() => (leaving = a.provider)}
						>
							<HugeiconsIcon icon={CloudIcon} class="h-4 w-4" />
							{t('cloud.disconnect')}
						</Popover.Close>
					</Popover.Content>
				</Popover.Root>
			{/if}
		</li>
	{/each}
</ul>
{#if status?.indexing}
	<p class="mt-3 flex items-center gap-2 px-2 text-xs text-muted-foreground" aria-live="polite">
		<AuraLoader class="h-4 w-4" />
		{progress}
	</p>
{:else if status?.pending && usable}
	<p class="mt-3 px-2 text-xs text-muted-foreground">
		{t('cloud.pending', { count: many(status.pending) })}
	</p>
{/if}

{#if kept.status && (kept.status.waiting || kept.status.songs)}
	{@const k = kept.status}
	<p class="mt-3 flex items-center gap-2 px-2 text-xs text-muted-foreground" aria-live="polite">
		{#if k.waiting && !k.failed}
			<AuraLoader class="h-4 w-4" />
			{t('own.keeping_now', { count: many(k.waiting), percent: k.percent ?? 0 })}
		{:else if k.waiting}
			{t('own.kept_failed', { reason: k.failed === 'disk' ? t('own.kept_disk') : cloudError(k.failed) })}
		{:else}
			{t('own.kept_line', { count: many(k.songs), size: bytes(k.size) })}
		{/if}
	</p>
{/if}

<div class="mt-7">
	{#if all?.songs}
		<AutoLists sources={['cloud']} />
		<OwnBrowse
			source="cloud"
			name={NAME}
			placeholder={t('own.search_cloud')}
			nothing={(query) => t('cloud.nothing_matches', { query })}
			tabs={['songs', 'albums', 'artists', 'genres', 'folders']}
		/>
	{:else if all && usable && status && !status.indexing && status.indexedAt}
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
