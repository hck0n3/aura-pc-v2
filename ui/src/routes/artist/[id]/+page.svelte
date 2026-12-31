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
		BookmarkCheck02Icon
	} from '@hugeicons/core-free-icons';
	import AuraLoader from '$lib/components/AuraLoader.svelte';
	import ErrorState from '$lib/components/ErrorState.svelte';
	import ArtistMotion from '$lib/components/ArtistMotion.svelte';
	import ArtistBio from '$lib/components/ArtistBio.svelte';
	import ArtistPinned from '$lib/components/ArtistPinned.svelte';
	import SectionHeading from '$lib/components/SectionHeading.svelte';
	import Shelf from '$lib/components/Shelf.svelte';
	import OwnOnArtist from '$lib/components/OwnOnArtist.svelte';
	import Shelves from '$lib/components/Shelves.svelte';
	import type { ShelfRow } from '$lib/shelfrows';
	import * as api from '$lib/api';
	import type { ArtistPage, BrowseItem, Completion, Discography, PlaylistPage, SongItem } from '$lib/api';
	import {
		addPick,
		openShare,
		auth,
		isSaved,
		playFrom,
		startRadio,
		toast,
		noteLibrary,
		toggleSaved
	} from '$lib/player.svelte';
	import { getCached, putCached } from '$lib/pagecache';
	import { keptUntil } from '$lib/pagekeep';
	import { openedFrom } from '$lib/seeall';
	import { take } from '$lib/ahead';
	import { anchorMenu, fitMenu, NO_ANCHOR } from '$lib/menu';
	import { askHideArtist, hiddenArtist, isHidden, seen, unhide } from '$lib/hidden.svelte';
	import { currentLocale, t } from '$lib/i18n.svelte';

	let artist = $state<ArtistPage | null>(null);
	let loading = $state(true);
	let error = $state<string | null>(null);
	let subscribed = $state(false);
	let subBusy = $state(false);
	let shuffleBusy = $state(false);
	let appearsOn = $state<BrowseItem[]>([]);
	/** Their own list of songs, of which YouTube Music's page shows the first five. */
	let popular = $state<SongItem[] | null>(null);
	/** Their own page is whole, hidden or not; anyone else hidden isn't on it. */
	const allowed = <T extends SongItem | BrowseItem>(items: T[]): T[] =>
		hiddenArtist(id, artist?.name) ? items : seen(items);
	let likedAll = $state<SongItem[]>([]);
	const liked = $derived(allowed(likedAll));
	// What the other stores list and YouTube Music doesn't show, once found.
	let found = $state<Discography | null>(null);
	let foundAll = $state(false);
	const guests = $derived.by(() => {
		const have = new Set(appearsOn.map((i) => i.id));
		return [...appearsOn, ...(found?.appearsOn ?? []).filter((i) => !have.has(i.id))];
	});
	const sections = $derived(found?.sections ?? artist?.sections ?? []);
	const tail = $derived(found?.tail ?? sections.length);
	const topSongs = $derived.by(() => {
		// An order kept from before the whole list was read has only the first of them.
		const ordered = found?.topSongs ?? [];
		const all = popular ?? artist?.topSongs ?? [];
		return allowed(ordered.length >= all.length ? ordered : all);
	});
	// After the records and the videos. Until the shelves are in their final order, nowhere.
	const library = $derived(found?.library ?? (foundAll ? sections.length : -1));
	const spotifyListeners = $derived(
		found?.spotifyListeners &&
			new Intl.NumberFormat(currentLocale.id.replace('_', '-'), {
				notation: 'compact',
				maximumFractionDigits: 1
			}).format(found.spotifyListeners)
	);
	const figures = $derived(
		[
			artist?.subscribers,
			artist?.monthlyListeners,
			spotifyListeners && t('artist.spotify_listeners', { count: spotifyListeners })
		].filter((f) => !!f)
	);
	let completions: Completion[] = [];

	const id = $derived(page.params.id ?? '');
	// The whole list of their songs, which the playlist page then completes.
	const songsHref = $derived(`/playlist/${artist?.topSongsId}?artist=${id}`);
	const likedId = $derived(api.likedById(id, artist?.name ?? ''));
	const hiddenHere = $derived(isHidden('artist', id));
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
		const shown = getCached<Awaited<ReturnType<typeof api.getArtistAppearsOn>>>(`appears:${cid}`);
		appearsOn = shown?.appearsOn ?? [];
		popular = shown?.songs ?? null;
		likedAll = [];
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
			loadLiked(cid, fresh);
			if (!shown) await loadAppearsOn(cid, fresh);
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
			const got = await api.getArtistAppearsOn(cid, a.topSongsId);
			if (cid !== id) return;
			appearsOn = got.appearsOn.filter((i) => !own.has(i.id));
			popular = got.songs;
			putCached(`appears:${cid}`, { ...got, appearsOn });
		} catch {}
	}

	// On this machine, so nothing waits for it; without it the shelf stays off.
	async function loadLiked(cid: string, a: ArtistPage) {
		if (!a.name) return;
		const songs = await api.artistLikedSongs(cid, a.name).catch(() => []);
		if (cid === id) likedAll = songs;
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
	// Followed or unfollowed on the phone or the TV while this page is open.
	$effect(() => {
		const off = api.onFollowed(({ channelId, on }) => {
			if (artist?.channelId === channelId && !subBusy) subscribed = on;
		});
		return () => void off.then((stop) => stop());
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
			await api.subscribe(who.channelId, next, who.name, item.thumbnail);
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

	function showMore(section: { title: string; items: BrowseItem[]; moreBrowseId?: string; moreParams?: string }) {
		openedFrom(section.moreBrowseId!, section.moreParams, section.items);
		const q = new URLSearchParams({ id: section.moreBrowseId!, title: section.title, artist: id });
		if (section.moreParams) q.set('params', section.moreParams);
		goto(`/list?${q.toString()}`);
	}

	const shelves = $derived.by<ShelfRow[]>(() => {
		const own: ShelfRow[] = sections.map((s) => ({
			...s,
			items: allowed(s.items),
			onMore: s.moreBrowseId ? () => showMore(s) : undefined
		}));
		if (!guests.length) return own;
		return own.toSpliced(tail, 0, {
			title: t('artist.appears_on'),
			items: allowed(guests),
			onMore: foundAll && found?.moreGuests ? moreGuests : undefined
		});
	});
	// Two or three to a line, never one alone: the last card takes the room left.
	const essentialsGrid = $derived.by(() => {
		const n = found?.essentials.length ?? 0;
		const two = n % 2 ? 'md:max-xl:[&>:last-child]:col-span-2' : '';
		const wide = n % 3 === 1 ? n % 2 === 1 : n % 3 === 2;
		return [
			'md:grid-cols-2',
			two,
			n % 3 === 1 ? '' : 'xl:grid-cols-3',
			wide ? 'xl:[&>:last-child]:col-span-2' : ''
		].join(' ');
	});
</script>

{#if loading}
	<div class="flex h-full items-center justify-center"><AuraLoader /></div>
{:else if error}
	<div class="p-6"><ErrorState message={error} onRetry={() => load(id)} /></div>
{:else if artist}
	<!-- Hero -->
	<div class="page-hero content-in relative flex min-h-[45vh] flex-col justify-end overflow-hidden">
		{#if artist.thumbnail}
			<img src={artist.thumbnail} alt="" class="absolute inset-0 h-full w-full object-cover object-[center_25%]" />
		{/if}
		<ArtistMotion artist={found?.appleArtist} />
		<div
			class="absolute inset-0 bg-gradient-to-t from-background via-background/60 to-background/10"
		></div>
		<div class="relative max-w-3xl p-8">
			<h1 class="font-heading text-5xl font-bold tracking-tight drop-shadow-lg">{artist.name}</h1>
			{#if figures.length}
				<p class="mt-2 flex flex-wrap gap-x-2 text-sm text-muted-foreground">
					{#each figures as figure, i (i)}
						<span>{#if i}<span class="mr-2" aria-hidden="true">•</span>{/if}{figure}</span>
					{/each}
				</p>
			{/if}
			<div class="mt-5 flex flex-wrap items-center gap-3">
				<!-- YouTube's own endless mix of the artist; Shuffle is the finite list of their songs. -->
				<button
					class="flex cursor-pointer items-center gap-2 rounded-full bg-primary px-5 py-2.5 text-sm font-semibold text-primary-foreground transition hover:opacity-90"
					onclick={() => startRadio('artist', id, artist?.name)}
				>
					<HugeiconsIcon icon={Radio02Icon} class="h-4 w-4" /> {t('common.radio')}
				</button>
				<button
					class="flex cursor-pointer items-center gap-2 rounded-full border px-5 py-2.5 text-sm font-semibold transition hover:bg-accent/10 disabled:cursor-default disabled:opacity-50"
					onclick={shuffle}
					disabled={!topSongs.length || shuffleBusy}
				>
					<HugeiconsIcon icon={ShuffleIcon} class="h-4 w-4" /> {t('common.shuffle')}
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
				{#if artist.name}
					<button
						class="flex cursor-pointer items-center gap-2 rounded-full border px-5 py-2.5 text-sm font-semibold transition hover:bg-accent/10 {hiddenHere
							? 'border-primary text-primary'
							: ''}"
						onclick={() => {
							if (hiddenHere) unhide('artist', id);
							else askHideArtist({ id, name: artist!.name! });
						}}
					>
						<HugeiconsIcon icon={UserBlock01Icon} class="h-4 w-4" />
						{t(hiddenHere ? 'hidden.recommend_again' : 'hidden.not_interested')}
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
		{#if topSongs.length}
			<Shelf
				title={t('artist.top_songs')}
				tracks={topSongs}
				onplay={(start) => playFrom(asItem(), topSongs, start)}
				onMore={artist.topSongsId ? () => goto(songsHref) : undefined}
			/>
		{/if}

		{#if found?.latest && allowed([found.latest]).length}
			<section>
				<SectionHeading title={t('artist.latest_release')} />
				<ArtistPinned item={found.latest} above={found.latest.subtitle} />
			</section>
		{/if}

		{#if found?.essentials.length}
			<section>
				<SectionHeading title={t('artist.essential_albums')} />
				<div class="grid gap-3 {essentialsGrid}">
					{#each found.essentials as { item, note } (item.id)}
						<ArtistPinned {item} below={note} />
					{/each}
				</div>
			</section>
		{/if}

		<!-- What the user has of them goes after the records and the videos, as on the phone. -->
		<Shelves sections={shelves.slice(0, Math.max(library, 0))} />
		{#if library >= 0 && liked.length}
			<Shelf
				title={t('artist.your_library')}
				tracks={liked}
				onMore={() => goto(`/playlist/${encodeURIComponent(likedId)}`)}
				onplay={(start) => playFrom(asItem(), liked, start)}
			/>
		{/if}
		{#if library >= 0 && artist.name}
			<!-- As the user's files name them, when the page was opened from there. -->
			{@const own = page.url.searchParams.get('own') ?? artist.name}
			<OwnOnArtist name={own} source="cloud" />
			<OwnOnArtist name={own} source="local" />
		{/if}
		<Shelves sections={shelves.slice(Math.max(library, 0))} />

		<ArtistBio
			name={artist.name}
			own={artist.description}
			bio={found?.bio}
			settled={foundAll && (found?.bioSettled ?? false)}
			songs={topSongs}
		/>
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
		data-glass="menu"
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
	</div>
{/if}
