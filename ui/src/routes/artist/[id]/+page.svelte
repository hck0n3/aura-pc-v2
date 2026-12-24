<script lang="ts">
	import { page } from '$app/state';
	import { goto } from '$app/navigation';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		ShuffleIcon,
		Radio02Icon,
		Add01Icon,
		Tick02Icon,
		MoreVerticalIcon,
		DashboardSquare02Icon,
		Share08Icon,
		UserBlock01Icon,
		BookmarkAdd02Icon,
		BookmarkCheck02Icon,
		ArrowRight01Icon
	} from '@hugeicons/core-free-icons';
	import AuraLoader from '$lib/components/AuraLoader.svelte';
	import TrackRow from '$lib/components/TrackRow.svelte';
	import TrackColumns, { ListColumns } from '$lib/components/TrackColumns.svelte';
	import ErrorState from '$lib/components/ErrorState.svelte';
	import ArtistBio from '$lib/components/ArtistBio.svelte';
	import ArtistPinned from '$lib/components/ArtistPinned.svelte';
	import SectionHeading from '$lib/components/SectionHeading.svelte';
	import Shelf from '$lib/components/Shelf.svelte';
	import * as api from '$lib/api';
	import type { ArtistPage, BrowseItem, Completion, Discography, PlaylistPage } from '$lib/api';
	import {
		addPick,
		openShare,
		auth,
		isSaved,
		playback,
		openAddToPlaylist,
		playFrom,
		startRadio,
		toast,
		noteLibrary,
		toggleSaved
	} from '$lib/player.svelte';
	import { getCached, putCached } from '$lib/pagecache';
	import { keptUntil } from '$lib/pagekeep';
	import { take } from '$lib/ahead';
	import { anchorMenu, fitMenu, NO_ANCHOR } from '$lib/menu';
	import { askHideArtist, isHidden, unhide } from '$lib/hidden.svelte';
	import { t } from '$lib/i18n.svelte';

	let artist = $state<ArtistPage | null>(null);
	let loading = $state(true);
	let error = $state<string | null>(null);
	let subscribed = $state(false);
	let subBusy = $state(false);
	let shuffleBusy = $state(false);
	let appearsOn = $state<BrowseItem[]>([]);
	// What the other stores list and YouTube Music doesn't show, once found.
	let found = $state<Discography | null>(null);
	let foundAll = $state(false);
	const guests = $derived.by(() => {
		const have = new Set(appearsOn.map((i) => i.id));
		return [...appearsOn, ...(found?.appearsOn ?? []).filter((i) => !have.has(i.id))];
	});
	const sections = $derived(found?.sections ?? artist?.sections ?? []);
	const tail = $derived(found?.tail ?? sections.length);
	const topSongs = $derived(found?.topSongs ?? artist?.topSongs ?? []);
	let completions: Completion[] = [];

	const id = $derived(page.params.id ?? '');
	// The whole list of their songs, which the playlist page then completes.
	const songsHref = $derived(`/playlist/${artist?.topSongsId}?artist=${id}`);
	const hiddenHere = $derived(isHidden('artist', id));
	const nowId = $derived(playback.now?.videoId);
	// Saved to the library on this machine (the signed-out counterpart of subscribing).
	const savedHere = $derived(isSaved(id));

	async function load(cid: string) {
		const key = `artist:${cid}`;
		const hit = getCached<ArtistPage>(key);
		if (hit) {
			artist = hit;
			subscribed = hit.subscribed;
			loading = false;
		} else {
			loading = true;
			artist = null;
		}
		error = null;
		const shown = getCached<BrowseItem[]>(`appears:${cid}`) ?? [];
		appearsOn = shown;
		found = getCached<Discography>(`discography:${cid}`);
		foundAll = false;
		let old = !!hit;
		try {
			const asked = take(key, () => api.getArtist(cid));
			const kept = hit ? null : await keptUntil(key, asked);
			if (kept && cid === id) {
				artist = kept.data;
				subscribed = kept.data.subscribed;
				loading = false;
				old = true;
			}
			const fresh = await asked;
			if (cid !== id) return; // superseded by navigation — drop the stale response
			artist = fresh;
			subscribed = fresh.subscribed;
			putCached(key, fresh);
			loading = false;
			if (!shown.length) await loadAppearsOn(cid, fresh);
			if (cid === id && !left) complete(cid);
		} catch (e) {
			if (cid !== id) return;
			if (!old) error = String(e);
		} finally {
			if (cid === id) loading = false;
		}
	}

	// Fetched after the page paints: it costs a second browse. Releases already on the artist's own
	// shelves (a single they co-lead) are dropped. A failure just leaves the shelf off.
	async function loadAppearsOn(cid: string, a: ArtistPage) {
		if (!a.topSongsId) return;
		try {
			const own = new Set(a.sections.flatMap((s) => s.items.map((i) => i.id)));
			const items = await api.getArtistAppearsOn(cid, a.topSongsId);
			if (cid !== id) return;
			appearsOn = items.filter((i) => !own.has(i.id));
			putCached(`appears:${cid}`, appearsOn);
		} catch {}
	}

	// Add what YouTube Music leaves out of the discography, as it is found. Last, because it asks
	// several stores: the page is whole and usable before it starts, and leaving the page ends it.
	async function complete(cid: string) {
		const labels = {
			albums: t('artist.shelf_albums'),
			singles: t('artist.shelf_singles'),
			live: t('artist.shelf_live'),
			compilations: t('artist.shelf_compilations'),
			playlists: t('artist.shelf_playlists'),
			videos: t('artist.shelf_videos'),
			similar: t('artist.shelf_similar')
		};
		const run = api.completeArtist(cid, $state.snapshot(appearsOn), labels, (d) => {
			if (cid !== id) return;
			found = d;
			putCached(`discography:${cid}`, d);
		});
		completions.push(run);
		// A failure leaves the page as YouTube Music has it.
		await run.done.catch(() => {});
		if (cid !== id || left) return;
		foundAll = true;
		// Last, so nothing on the page waits for it: the first songs of the stores' lists, to open at once.
		const lists = sections.flatMap((s) => s.items.map((i) => i.id)).filter(api.isStoreList);
		if (!lists.length) return;
		const preparing = api.prepareLists([...new Set(lists)]);
		completions.push(preparing);
		preparing.done.catch(() => {});
	}

	function moreGuests() {
		const cid = id;
		if (!found) return;
		found = { ...found, moreGuests: false };
		const run = api.completeGuests(cid, (items) => {
			if (cid !== id || !found) return;
			found = { ...found, appearsOn: [...found.appearsOn, ...items] };
		});
		completions.push(run);
		run.done.catch(() => {});
	}

	// The page can be gone by the time its first requests answer.
	let left = false;
	$effect(() => {
		if (id) load(id);
		return () => {
			for (const c of completions) c.stop();
			completions = [];
		};
	});
	$effect(() => () => {
		left = true;
	});

	// ⋯ options menu, positioned `fixed` at the button so it isn't clipped (matches the album page).
	let menuOpen = $state(false);
	let anchor = $state(NO_ANCHOR);

	function openMenu(e: MouseEvent) {
		anchor = anchorMenu(e);
		menuOpen = true;
	}

	// This artist as a card, for the sidebar's last-played sort and the Shortcuts grid.
	const asItem = (): BrowseItem => ({
		kind: 'artist',
		id,
		title: artist?.name ?? t('common.artist_singular'),
		subtitle: artist?.subscribers,
		// Cards elsewhere carry the round avatar; the banner is only the fallback.
		thumbnail: artist?.avatar ?? artist?.thumbnail
	});

	// Shuffles the whole top-songs playlist (what "See all" opens), not just the 5 rows on this
	// page. The backend walks the continuation in the background, so playback starts immediately
	// on the first ~100. Artists without that playlist fall back to the visible rows.
	async function shuffle() {
		if (!artist || shuffleBusy) return;
		const pid = artist.topSongsId;
		if (pid) {
			const cid = id;
			shuffleBusy = true;
			try {
				const key = `playlist:${pid}`;
				const pl = getCached<PlaylistPage>(key) ?? (await api.getPlaylist(pid));
				if (cid !== id) return; // navigated away mid-fetch
				putCached(key, pl);
				if (pl.items.length) {
					playFrom(asItem(), pl.items, null, pid, true, pl.continuation);
					return;
				}
			} catch (e) {
				toast.error(String(e));
				return;
			} finally {
				shuffleBusy = false;
			}
		}
		if (topSongs.length) playFrom(asItem(), topSongs, null, undefined, true);
	}

	async function toggleSub() {
		if (!artist || subBusy) return;
		// Everything below the await names the artist this click was about, not whoever the page is
		// showing by the time YouTube answers (same guard as `shuffle`).
		const who = artist;
		const cid = id;
		const item = asItem();
		const next = !subscribed;
		subBusy = true;
		subscribed = next; // optimistic
		try {
			await api.subscribe(who.channelId, next, who.name);
			putCached(`artist:${cid}`, { ...who, subscribed: next }); // keep the cache truthful
			if (cid === id) subscribed = next; // left and came back: `load` repainted the old answer
			noteLibrary(item, next); // so every card's menu agrees the artist is in the library
			toast.success(
				next ? t('toasts.subscribed', { name: who.name ?? '' }) : t('toasts.unsubscribed')
			);
		} catch (e) {
			if (cid === id) subscribed = !next; // revert, unless we've since left that artist
			toast.error(String(e));
		} finally {
			subBusy = false;
		}
	}

	function showMore(section: { title: string; moreBrowseId?: string; moreParams?: string }) {
		const q = new URLSearchParams({ id: section.moreBrowseId!, title: section.title, artist: id });
		if (section.moreParams) q.set('params', section.moreParams);
		goto(`/list?${q.toString()}`);
	}

	const cols = new ListColumns(() => topSongs);
</script>

{#snippet shelves(list: ArtistPage['sections'])}
	{#each list as section, i (i + ':' + section.title)}
		<Shelf
			title={section.title}
			items={section.items}
			onMore={section.moreBrowseId ? () => showMore(section) : undefined}
		/>
	{/each}
{/snippet}

{#if loading}
	<div class="flex h-full items-center justify-center"><AuraLoader /></div>
{:else if error}
	<div class="p-6"><ErrorState message={error} onRetry={() => load(id)} /></div>
{:else if artist}
	<!-- Hero -->
	<div class="page-hero content-in relative flex min-h-[45vh] flex-col justify-end overflow-hidden">
		{#if artist.thumbnail}
			<img src={artist.thumbnail} alt="" class="absolute inset-0 h-full w-full object-cover" />
		{/if}
		<div
			class="absolute inset-0 bg-gradient-to-t from-background via-background/60 to-background/10"
		></div>
		<div class="relative max-w-3xl p-8">
			<h1 class="font-heading text-5xl font-bold tracking-tight drop-shadow-lg">{artist.name}</h1>
			{#if artist.subscribers || artist.monthlyListeners}
				<p class="mt-2 text-sm text-muted-foreground">
					{#if artist.subscribers}{artist.subscribers}{/if}
					{#if artist.subscribers && artist.monthlyListeners}<br />{/if}
					{#if artist.monthlyListeners}{artist.monthlyListeners}{/if}
				</p>
			{/if}
			<ArtistBio
				name={artist.name}
				own={artist.description}
				bio={found?.bio}
				settled={foundAll && (found?.bioSettled ?? false)}
				songs={topSongs}
			/>
			<div class="mt-5 flex items-center gap-3">
				<button
					class="flex items-center gap-2 rounded-full bg-primary px-5 py-2.5 text-sm font-semibold text-primary-foreground transition hover:opacity-90 disabled:opacity-50"
					onclick={shuffle}
					disabled={!artist.topSongs.length || shuffleBusy}
				>
					<HugeiconsIcon icon={ShuffleIcon} class="h-4 w-4" /> {t('common.shuffle')}
				</button>
				<!-- The deep counterpart to Shuffle above: that one is the finite top-songs playlist,
				     this one asks YouTube for the artist's own endless mix. -->
				<button
					class="flex cursor-pointer items-center gap-2 rounded-full border px-5 py-2.5 text-sm font-semibold transition hover:bg-accent/10"
					onclick={() => startRadio('artist', id, artist?.name)}
				>
					<HugeiconsIcon icon={Radio02Icon} class="h-4 w-4" /> {t('common.radio')}
				</button>
				<!-- Subscribing is a YouTube write action. Signed out, the same slot saves the artist to
				     the local library instead of offering a button that can only fail. -->
				{#if auth.account?.signedIn}
					<button
						class="flex items-center gap-2 rounded-full border px-5 py-2.5 text-sm font-semibold transition hover:bg-accent/10 disabled:opacity-60 {subscribed
							? 'border-primary text-primary'
							: ''}"
						onclick={toggleSub}
						disabled={subBusy}
					>
						<HugeiconsIcon icon={Add01Icon} altIcon={Tick02Icon} showAlt={subscribed} class="h-4 w-4" />
						{subscribed ? t('artist.subscribed') : t('artist.subscribe')}
					</button>
				{:else}
					<button
						class="flex cursor-pointer items-center gap-2 rounded-full border px-5 py-2.5 text-sm font-semibold transition hover:bg-accent/10 {savedHere
							? 'border-primary text-primary'
							: ''}"
						onclick={() =>
							toast.success(
								toggleSaved(asItem()) ? t('library.in_library') : t('common.remove')
							)}
					>
						<HugeiconsIcon
							icon={BookmarkAdd02Icon}
							altIcon={BookmarkCheck02Icon}
							showAlt={savedHere}
							class="h-4 w-4"
						/>
						{savedHere ? t('library.in_library') : t('library.save_to_library')}
					</button>
				{/if}
				<button
					class="flex h-10 w-10 cursor-pointer items-center justify-center rounded-full border text-muted-foreground transition hover:bg-accent/10 hover:text-foreground"
					onclick={openMenu}
					aria-label={t('common.more')}
				>
					<HugeiconsIcon icon={MoreVerticalIcon} class="h-5 w-5" />
				</button>
			</div>
		</div>
	</div>

	<div class="content-in flex flex-col gap-8 p-6">
		{#if artist.topSongs.length}
			<section>
				<!-- Same header shape as Shelf: title and "See all" both navigate. -->
				<div class="mb-3 flex items-baseline justify-between gap-3">
					{#if artist.topSongsId}
						<button
							class="min-w-0 cursor-pointer text-left hover:underline"
							onclick={() => goto(songsHref)}
							title={t('common.see_all')}
						>
							<h2 class="truncate font-heading text-xl font-bold">{t('artist.top_songs')}</h2>
						</button>
						<button
							class="flex shrink-0 cursor-pointer items-center gap-0.5 text-xs font-medium text-muted-foreground transition-colors hover:text-foreground"
							onclick={() => goto(songsHref)}
						>
							{t('common.see_all')}
							<HugeiconsIcon icon={ArrowRight01Icon} class="h-3.5 w-3.5" />
						</button>
					{:else}
						<h2 class="truncate font-heading text-xl font-bold">{t('artist.top_songs')}</h2>
					{/if}
				</div>
				<div bind:clientWidth={cols.px}>
					<TrackColumns available={cols.available} columns={cols.shown} numbered={false} sticky={false} />
					{#each topSongs as song, i (song.video_id + i)}
						<TrackRow
							{song}
							columns={cols.shown}
							active={song.video_id === nowId}
							onplay={() => playFrom(asItem(), topSongs, i)}
							onAdd={() => openAddToPlaylist(song)}
						/>
					{/each}
				</div>
			</section>
		{/if}

		{#if found?.latest}
			<section>
				<SectionHeading title={t('artist.latest_release')} />
				<div class="max-w-xl">
					<ArtistPinned item={found.latest} above={found.latest.subtitle} />
				</div>
			</section>
		{/if}

		{#if found?.essentials.length}
			<section>
				<SectionHeading title={t('artist.essential_albums')} />
				<div class="grid gap-3 md:grid-cols-2 xl:grid-cols-3">
					{#each found.essentials as { item, note } (item.id)}
						<ArtistPinned {item} below={note} />
					{/each}
				</div>
			</section>
		{/if}

		{@render shelves(sections.slice(0, tail))}

		{#if guests.length}
			<Shelf
				title={t('artist.appears_on')}
				items={guests}
				onMore={foundAll && found?.moreGuests ? moreGuests : undefined}
			/>
		{/if}

		{@render shelves(sections.slice(tail))}
	</div>
{/if}

{#if menuOpen}
	<button
		class="fixed inset-0 z-40 cursor-default"
		onclick={() => (menuOpen = false)}
		oncontextmenu={(e) => {
			e.preventDefault();
			menuOpen = false;
		}}
		aria-label={t('common.close')}
	></button>
	<div
		class="fixed z-50 min-w-52 animate-in rounded-lg border bg-popover p-1 text-popover-foreground shadow-xl duration-150 fade-in-0 zoom-in-95"
		style={anchor.style}
		{@attach fitMenu(anchor)}
	>
		<button
			class="flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-accent/10"
			onclick={() => {
				menuOpen = false;
				addPick(asItem());
			}}
		>
			<HugeiconsIcon icon={DashboardSquare02Icon} class="h-4 w-4" /> {t('home.add_shortcut')}
		</button>
		<button
			class="flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-accent/10"
			onclick={() => {
				menuOpen = false;
				openShare(asItem());
			}}
		>
			<HugeiconsIcon icon={Share08Icon} class="h-4 w-4" /> {t('player.share')}
		</button>
		{#if artist?.name}
			<button
				class="flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-accent/10"
				onclick={() => {
					menuOpen = false;
					if (hiddenHere) unhide('artist', id);
					else askHideArtist({ id, name: artist!.name! });
				}}
			>
				<HugeiconsIcon icon={UserBlock01Icon} class="h-4 w-4" /> {t(hiddenHere ? 'hidden.recommend_again' : 'hidden.not_interested')}
			</button>
		{/if}
	</div>
{/if}
