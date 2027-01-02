<script lang="ts">
	// The Library page's Local tab: the music that lives on this machine, as a player of its own. What
	// Aura downloaded is always here, next to the music of the folders the user adds, however much that
	// is (`own.svelte.ts`). Works signed out, offline, and with a drive unplugged.
	import { onMount, untrack } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { goto } from '$app/navigation';
	import { open } from '@tauri-apps/plugin-dialog';
	import {
		Add01Icon,
		Copy01Icon,
		Delete02Icon,
		Folder01Icon,
		FolderRemoveIcon,
		UserMultiple02Icon,
		PlayIcon,
		Playlist02Icon,
		RefreshIcon,
		ShuffleIcon
	} from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import { Button } from '$lib/components/ui/button';
	import * as Dialog from '$lib/components/ui/dialog';
	import AuraLoader from './AuraLoader.svelte';
	import AutoLists from './AutoLists.svelte';
	import OwnBrowse from './OwnBrowse.svelte';
	import ArtistSplitDialog from './ArtistSplitDialog.svelte';
	import OwnTile from './OwnTile.svelte';
	import { artistPage } from '$lib/browse';
	import { t } from '$lib/i18n.svelte';
	import {
		bytes,
		changeLocalFolders,
		lasting,
		localFolders,
		many,
		ownMusic,
		songsLine,
		watchOwn
	} from '$lib/own.svelte';
	import { toast } from '$lib/player.svelte';
	import { thumb, wideThumb } from '$lib/thumb';

	const music = ownMusic.local;
	const all = $derived(music.overview);
	const folders = $derived(localFolders.status?.folders ?? []);
	const NAME = $derived(t('local.hero_title'));

	onMount(() => {
		// Files come and go while the app runs. Rust lets a while pass between two of these.
		api.localScan(false).catch(() => {});
		return watchOwn('local');
	});

	const progress = $derived.by(() => {
		const p = localFolders.progress;
		if (!p) return '';
		return p.toRead
			? t('cloud.reading', { done: many(p.read), total: many(p.toRead) })
			: `${t('local.scanning')} ${p.found ? songsLine(p.found) : ''}`;
	});

	const facts = $derived.by(() => {
		if (!all) return [];
		const share = Math.round((all.hires / all.songs) * 100);
		return [
			all.size ? bytes(all.size) : '',
			share ? t('own.hires_share', { percent: share }) : '',
			all.secs ? t('own.lasts', { time: lasting(all.secs) }) : ''
		].filter(Boolean);
	});

	const tiles = $derived.by(() => {
		if (!all) return [];
		const { faces, years } = all;
		const at = (view: api.OwnView) => music.view === view && !music.place;
		return [
			{
				title: t('common.albums'),
				line: many(all.albums),
				faces: faces.albums,
				colors: '#8B5CF6, #4C1D95',
				on: at('albums'),
				go: () => music.show('albums')
			},
			{
				title: t('common.artists'),
				line: many(all.artists),
				faces: faces.artists,
				colors: '#FF5C8A, #B3205C',
				on: at('artists'),
				go: () => music.show('artists')
			},
			{
				title: t('own.genres'),
				line: many(all.genres),
				faces: faces.genres,
				colors: '#FFB547, #B5620B',
				on: at('genres'),
				go: () => music.show('genres')
			},
			{
				title: t('local.folders'),
				line:
					all.folders === 1 ? t('cloud.folder_one') : t('cloud.folder_count', { count: many(all.folders) }),
				faces: faces.folders,
				colors: '#2FA6F0, #114A86',
				on: at('folders') || !!music.place?.folder,
				go: () => music.show('folders')
			},
			{
				title: 'Hi-Res',
				line: many(all.hires),
				faces: faces.hires,
				colors: '#1FC9B0, #0B6E6E',
				on: !!music.place?.hires,
				go: () => music.enter({ name: 'Hi-Res', hires: true })
			},
			{
				title: t('own.years'),
				line: years ? (years[0] === years[1] ? `${years[0]}` : `${years[0]} – ${years[1]}`) : '0',
				faces: faces.years,
				colors: '#6A5BFF, #2A1F8F',
				on: at('years'),
				go: () => music.show('years')
			}
		];
	});

	// --- the photo on top --------------------------------------------------------------------------
	/** Of the artist there is most of that has one. */
	let photo = $state<{ of: string; url?: string }>();
	const channels = $derived((all?.leads ?? []).flatMap((l) => l.channel ?? []));
	$effect(() => {
		const of = channels.join();
		if (!all || untrack(() => photo?.of) === of) return;
		const ids = channels.slice(0, 3);
		(async () => {
			let url: string | undefined;
			for (const id of ids) if ((url = (await artistPage(id))?.thumbnail)) break;
			if (channels.join() === of) photo = { of, url };
		})();
	});
	const cover = $derived(all?.covers[0]);
	// A size the CDN doesn't have steps down to the picture as it came. The cover waits for the photo,
	// so one doesn't flash before the other.
	const sources = $derived([
		...(photo?.url ? [wideThumb(photo.url, 1920), photo.url] : []),
		...(cover && photo ? [thumb(cover, 1200)!] : [])
	]);
	let missed = $state(0);
	$effect(() => {
		void sources[0];
		missed = 0;
	});

	// --- the folders -------------------------------------------------------------------------------
	let managing = $state(false);
	async function pickFolder() {
		const dir = await open({ directory: true, multiple: false, title: t('local.pick_folder_dialog') });
		if (typeof dir === 'string') await changeLocalFolders(api.localAddFolder(dir));
	}
	async function forget(path: string) {
		if (await changeLocalFolders(api.localRemoveFolder(path))) toast.success(t('toasts.folder_removed'));
	}
	const excluded = $derived(localFolders.status?.excluded ?? []);
	const shortest = $derived(localFolders.status?.shortest ?? 0);
	const SHORTEST = [0, 15, 30, 60, 90, 120, 180];
	async function pickExcluded() {
		const dir = await open({ directory: true, multiple: false, title: t('own.exclude_dialog') });
		if (typeof dir !== 'string') return;
		const inside = folders.some(
			(f) => dir.length > f.path.length && /[\\/]/.test(dir.slice(f.path.length)[0] ?? '') && dir.startsWith(f.path)
		);
		if (!inside) return void toast.error(t('own.exclude_outside'));
		await changeLocalFolders(api.localExclude(dir, true));
	}
	async function readAgain() {
		await api.localReadAgain().catch((e) => toast.error(String(e)));
		toast.success(t('own.reading_again'));
	}
	let splitting = $state(false);
	const PILL = 'gap-2 rounded-full bg-background/60';
</script>

{#if sources[missed]}
	<!-- Behind the page's own tabs too, up to the window's top edge (`page-wash`), and gone into the
	     page before the text on the left. -->
	<div class="page-wash pointer-events-none absolute right-0 top-0 -z-10 h-[38rem] overflow-hidden" aria-hidden="true">
		{#key sources[missed]}
			<img
				src={sources[missed]}
				alt=""
				class="absolute right-0 top-0 h-full w-[62%] object-cover object-[center_22%]"
				draggable="false"
				onerror={() => (missed += 1)}
			/>
		{/key}
		<div
			class="absolute inset-0 bg-gradient-to-r from-background from-38% via-background/45 via-60% to-transparent to-85%"
		></div>
		<div class="absolute inset-0 bg-gradient-to-b from-transparent from-45% to-background"></div>
	</div>
{/if}

{#snippet folderButton()}
	<Button variant="outline" size="sm" class={PILL} onclick={() => (managing = true)}>
		<HugeiconsIcon icon={Folder01Icon} class="h-4 w-4" /> {t('local.folders')}
	</Button>
{/snippet}

<p class="text-xs font-bold uppercase tracking-[0.16em]">{t('local.hero_title')}</p>
{#if !all}
	<div class="flex justify-center py-20"><AuraLoader class="h-8 w-8" /></div>
{:else if !all.songs}
	<h2 class="mt-2 font-heading text-5xl font-black leading-none tracking-[-0.04em] xl:text-6xl">
		{t('local.on_this_computer')}
	</h2>
	{#if progress}
		<p class="mt-4 flex items-center gap-2 text-sm text-muted-foreground" aria-live="polite">
			<AuraLoader class="h-4 w-4" />
			{progress}
		</p>
	{:else}
		<p class="mt-4 max-w-xl text-sm text-muted-foreground">
			{folders.length ? t('local.nothing_playable') : t('local.nothing_yet')}
		</p>
	{/if}
	<div class="mt-5">{@render folderButton()}</div>
{:else}
	<h2
		class="mt-2 max-w-[9em] font-heading text-6xl font-black leading-[0.95] tracking-[-0.045em] xl:text-8xl"
	>
		{songsLine(all.songs)}
	</h2>
	<p class="mt-4 text-base text-foreground/85">{facts.join('  ·  ')}</p>
	<div class="mt-5 flex flex-wrap items-center gap-2">
		<Button size="sm" class="gap-2 rounded-full" onclick={() => music.playAll(false, NAME, true)}>
			<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" /> {t('common.play_all')}
		</Button>
		<Button size="sm" variant="outline" class={PILL} onclick={() => music.playAll(true, NAME, true)}>
			<HugeiconsIcon icon={ShuffleIcon} class="h-4 w-4" /> {t('common.shuffle')}
		</Button>
		{@render folderButton()}
		{#if all.playlists}
			<Button
				size="sm"
				variant="outline"
				class={PILL}
				aria-pressed={music.view === 'playlists'}
				onclick={() => music.show('playlists')}
			>
				<HugeiconsIcon icon={Playlist02Icon} class="h-4 w-4" />
				{t('common.playlists')}
				<span class="tabular-nums opacity-70">{many(all.playlists)}</span>
			</Button>
		{/if}
		<Button size="sm" variant="outline" class={PILL} onclick={() => goto('/twice?source=local')}>
			<HugeiconsIcon icon={Copy01Icon} class="h-4 w-4" /> {t('own.twice.button')}
		</Button>
		{#if progress}
			<span class="ml-2 flex items-center gap-2 text-xs text-foreground/80" aria-live="polite">
				<AuraLoader class="h-4 w-4" />
				{progress}
			</span>
		{/if}
	</div>

	<div class="mb-8 mt-8 grid grid-cols-2 gap-3 md:grid-cols-3 min-[70rem]:grid-cols-6">
		{#each tiles as tile (tile.colors)}
			<OwnTile
				title={tile.title}
				line={tile.line}
				faces={tile.faces}
				colors={tile.colors}
				active={tile.on}
				onclick={() => (tile.on ? music.show('songs') : tile.go())}
			/>
		{/each}
	</div>

	<AutoLists sources={['local']} />

	<OwnBrowse
		source="local"
		name={NAME}
		placeholder={t('own.search_in', { count: many(all.songs) })}
		nothing={(query) => t('local.nothing_matches_device', { query })}
	/>
{/if}

<Dialog.Root bind:open={managing}>
	<Dialog.Content class="max-h-[85vh] grid-cols-[minmax(0,1fr)] overflow-y-auto sm:max-w-xl">
		<Dialog.Header>
			<Dialog.Title>{t('local.folders')}</Dialog.Title>
			<Dialog.Description>{t('local.folders_hint')}</Dialog.Description>
		</Dialog.Header>
		{#if folders.length}
			<ul class="flex max-h-80 flex-col gap-1 overflow-y-auto">
				{#each folders as folder (folder.path)}
					<li class="flex items-center justify-between gap-3 rounded-lg px-2 py-2 hover:bg-accent/10">
						<div class="min-w-0">
							<div class="font-mono text-xs [overflow-wrap:anywhere]">{folder.path}</div>
							<div class="mt-0.5 text-xs text-muted-foreground">
								{songsLine(folder.songs)}{folder.size ? ` · ${bytes(folder.size)}` : ''}
							</div>
							{#if !folder.online}
								<div class="mt-0.5 text-xs text-primary">{t('own.unplugged')}</div>
							{/if}
						</div>
						<button
							class="flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-full text-muted-foreground transition hover:bg-destructive/10 hover:text-destructive"
							aria-label={t('a11y.remove_folder')}
							onclick={() => forget(folder.path)}
						>
							<HugeiconsIcon icon={Delete02Icon} class="h-4 w-4" />
						</button>
					</li>
				{/each}
			</ul>
		{:else}
			<p class="text-sm text-muted-foreground">{t('local.no_folders')}</p>
		{/if}
		{#if folders.length}
			<div class="flex flex-col gap-4 border-t pt-4 text-sm">
				<div>
					<div class="font-semibold">{t('own.shortest')}</div>
					<p class="mb-2 text-xs text-muted-foreground">{t('own.shortest_hint')}</p>
					<div class="flex flex-wrap gap-1.5">
						{#each SHORTEST as secs (secs)}
							<button
								class="cursor-pointer rounded-full border px-3 py-1 text-xs {shortest === secs
									? 'border-primary bg-primary text-primary-foreground'
									: ''}"
								aria-pressed={shortest === secs}
								onclick={() => changeLocalFolders(api.localSetShortest(secs))}
							>
								{secs ? t('own.shortest_secs', { secs }) : t('own.shortest_none')}
							</button>
						{/each}
					</div>
				</div>
				<div>
					<div class="flex items-center justify-between gap-3">
						<div class="font-semibold">{t('own.excluded')}</div>
						<Button variant="outline" size="sm" class="gap-2" onclick={pickExcluded}>
							<HugeiconsIcon icon={FolderRemoveIcon} class="h-4 w-4" /> {t('own.exclude')}
						</Button>
					</div>
					<p class="text-xs text-muted-foreground">{t('own.excluded_hint')}</p>
					{#each excluded as path (path)}
						<div class="mt-1 flex items-center justify-between gap-3 rounded-lg px-2 py-1.5 hover:bg-accent/10">
							<span class="min-w-0 font-mono text-xs [overflow-wrap:anywhere]">{path}</span>
							<Button variant="ghost" size="sm" onclick={() => changeLocalFolders(api.localExclude(path, false))}>
								{t('own.include')}
							</Button>
						</div>
					{/each}
				</div>
				<div class="flex flex-wrap gap-2">
					<Button variant="outline" size="sm" class="gap-2" onclick={() => (splitting = true)}>
						<HugeiconsIcon icon={UserMultiple02Icon} class="h-4 w-4" /> {t('own.split')}
					</Button>
					<Button variant="outline" size="sm" class="gap-2" disabled={!!localFolders.progress} onclick={readAgain}>
						<HugeiconsIcon icon={RefreshIcon} class="h-4 w-4" /> {t('own.read_again')}
					</Button>
				</div>
			</div>
		{/if}
		{#if progress}
			<p class="flex items-center gap-2 text-xs text-muted-foreground" aria-live="polite">
				<AuraLoader class="h-4 w-4" />
				{progress}
			</p>
		{/if}
		<Dialog.Footer>
			<Button
				variant="ghost"
				size="sm"
				class="gap-2"
				disabled={!!localFolders.progress || !folders.length}
				onclick={() => api.localScan(true).catch((e) => toast.error(String(e)))}
			>
				<HugeiconsIcon icon={RefreshIcon} class="h-4 w-4" />
				{localFolders.progress ? t('local.scanning') : t('local.rescan')}
			</Button>
			<Button variant="outline" size="sm" class="gap-2" onclick={pickFolder}>
				<HugeiconsIcon icon={Add01Icon} class="h-4 w-4" /> {t('local.add_folder')}
			</Button>
		</Dialog.Footer>
	</Dialog.Content>
</Dialog.Root>
<ArtistSplitDialog bind:open={splitting} />
