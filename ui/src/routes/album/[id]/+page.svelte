<script lang="ts">
    import { page } from "$app/state";
    import { goto } from "$app/navigation";
    import { HugeiconsIcon } from "@hugeicons/svelte";
    import {
        PlayIcon,
        Download04Icon,
        MoreVerticalIcon,
        ShuffleIcon,
        SparklesIcon,
        PlayListAddIcon,
        Radio02Icon,
        ArrowUpNarrowWideIcon,
        ArrowDownWideNarrowIcon,
        DashboardSquare02Icon,
        Share08Icon,
        BookmarkAdd02Icon,
        BookmarkCheck02Icon,
        UserListIcon,
        Vynil02Icon,
    } from "@hugeicons/core-free-icons";
    import { downloadItem } from "$lib/browse";
    import { openDownload } from "$lib/downloads.svelte";
    import { artistHref } from "$lib/podcasts";
    import FollowMark from "$lib/components/FollowMark.svelte";
    import SectionHeading from "$lib/components/SectionHeading.svelte";
    import TrackRow from "$lib/components/TrackRow.svelte";
    import CoverFallback from "$lib/components/CoverFallback.svelte";
    import TrackColumns, { ListColumns } from "$lib/components/TrackColumns.svelte";
    import AlbumPanel from "$lib/components/AlbumPanel.svelte";
    import AlbumFacts from "$lib/components/AlbumFacts.svelte";
    import Shelves from "$lib/components/Shelves.svelte";
    import type { ShelfRow } from "$lib/shelfrows";
    import { genreLabel, genreOf } from "$lib/songfacts.svelte";
    import TrackSelectionBar from "$lib/components/TrackSelectionBar.svelte";
    import OwnKeep from "$lib/components/OwnKeep.svelte";
    import TrackSelectButton from "$lib/components/TrackSelectButton.svelte";
    import { trackSelection } from "$lib/selection.svelte";
    import TrackFilter, {
        filterTracks,
    } from "$lib/components/TrackFilter.svelte";
    import AuraLoader from "$lib/components/AuraLoader.svelte";
    import ErrorState from "$lib/components/ErrorState.svelte";
    import ShuffleCount from "$lib/components/discover/ShuffleCount.svelte";
    import ArtistLine from "$lib/components/ArtistLine.svelte";
    import ExplicitIcon from "$lib/components/ExplicitIcon.svelte";
    import * as api from "$lib/api";
    import type { AlbumPage, ArtistPage, BrowseItem, SongItem } from "$lib/api";
    import {
        addPick,
        openShare,
        auth,
        enqueue,
        isSaved,
        playback,
        openAddManyToPlaylist,
        playFrom,
        playSmartMix,
        startRadio,
        toast,
        noteLibrary,
        toggleSaved,
    } from "$lib/player.svelte";
    import { getCached, putCached } from "$lib/pagecache";
    import { keptUntil } from "$lib/pagekeep";
    import { openedFrom, take } from "$lib/ahead";
    import TrackRowSkeleton from "$lib/components/TrackRowSkeleton.svelte";
    import { thumb } from "$lib/thumb";
    import { coverMissed } from "$lib/cover";
    import { anchorMenu, fitMenu, NO_ANCHOR, toBody } from "$lib/menu";
    import { hiddenArtist, isHidden, seen } from "$lib/hidden.svelte";
    import { t } from "$lib/i18n.svelte";

    let album = $state<AlbumPage | null>(null);
    let loading = $state(true);
    // Headed by the card it was opened from while the songs come in.
    let filling = $state(false);
    let error = $state<string | null>(null);
    let expanded = $state(false);
    // ⋯ options menu, `fixed` and anchored under the button so the header can't clip it.
    let menuOpen = $state(false);
    let anchor = $state(NO_ANCHOR);

    function openMenu(e: MouseEvent) {
        anchor = anchorMenu(e);
        menuOpen = true;
    }
    // Header filter box: matches title / artist / album.
    let query = $state("");

    const id = $derived(page.params.id ?? "");
    const isLocal = $derived(api.isLocalId(id));
    const isLocalArtist = $derived(id.startsWith(api.LOCAL_ARTIST_PREFIX));
    // A local album holds the tracks the user doesn't have too, streamed like any other. With no
    // connection it is only theirs, which play from their files.
    let online = $state(navigator.onLine);
    const own = $derived(new Set(album?.own));
    /** A hidden album or a hidden artist's, opened on purpose, is whole. */
    const whole = $derived(
        !!album &&
            (isLocalArtist
                ? hiddenArtist(id, album.title)
                : isHidden("album", id) ||
                  hiddenArtist(album.artistId, album.artist) ||
                  !!album.artistRuns?.some((r) => hiddenArtist(r.id, r.text))),
    );
    const allowed = <T extends SongItem | BrowseItem>(list: T[]): T[] => (whole ? list : seen(list));
    const items = $derived(
        allowed(
            isLocal && !online
                ? (album?.items.filter((s) => own.has(s.video_id)) ?? [])
                : (album?.items ?? []),
        ),
    );
    const missing = $derived(items.filter((s) => !own.has(s.video_id)));
    // The rows actually on screen. Identical to `items` with no query typed.
    const shown = $derived(filterTracks(items, query));
    const selection = trackSelection(() => items, () => shown, () => `${auth.epoch}:${id}`);
    // The optional columns (`TrackColumns`). Album is never one here: every row would repeat the title.
    const list = new ListColumns(() => items, true, () => facts?.genre ?? "");
    // What iTunes says of this very album. Its genre stands for every row; with none, each row falls
    // back to its own artist's.
    let facts = $state.raw<{ genre: string | null; released: string | null } | null>(null);
    const lead = $derived(album?.artistRuns?.find((r) => r.id)?.text ?? album?.artist);
    const year = $derived(album?.items.find((i) => i.year)?.year);
    $effect(() => {
        facts = null;
        const title = album?.title;
        if (filling || !title || !lead || isLocalArtist) return;
        let gone = false;
        api.albumFacts(lead, title, year)
            .then((f) => gone || (facts = f))
            .catch(() => {});
        return () => (gone = true);
    });
    const genre = $derived(
        genreLabel(facts?.genre) || album?.items.map(genreOf).find((g) => g) || "",
    );
    // Who made it, for the panel. The artist page's own cache: opening it from here is instant, and the
    // other way round.
    let artist = $state.raw<ArtistPage | null>(null);
    $effect(() => {
        const who = album?.artistId;
        artist = null;
        if (filling || !who || api.isLocalId(who)) return;
        const hit = getCached<ArtistPage>(`artist:${who}`);
        if (hit) return void (artist = hit);
        let gone = false;
        const asked = api.getArtist(who);
        // A local page is whole with no connection: so is what was read of its artist before.
        keptUntil(`artist:${who}`, asked).then((kept) => {
            if (kept && !gone) artist ??= kept.data;
        });
        asked
            .then((found) => {
                putCached(`artist:${who}`, found);
                if (!gone) artist = found;
            })
            .catch(() => {}); // the album is whole without it
        return () => (gone = true);
    });
    const others = $derived.by(() => {
        const known = new Set([id, album?.webId]);
        const out: BrowseItem[] = [];
        for (const item of artist?.sections.flatMap((s) => s.items) ?? []) {
            if (item.kind !== "album" || known.has(item.id) || item.title === album?.title) continue;
            known.add(item.id);
            out.push(item);
        }
        return allowed(out).slice(0, 6);
    });
    const shelves = $derived<ShelfRow[]>(
        ((isLocalArtist ? artist?.sections : album?.sections) ?? []).map((s) => ({
            ...s,
            items: allowed(s.items),
            onMore: s.moreBrowseId ? () => showMore(s) : undefined,
        })),
    );
    // Their songs the user doesn't have, under the ones they do.
    const popular = $derived(
        isLocalArtist && online
            ? allowed(artist?.topSongs ?? []).filter((s) => !own.has(s.video_id))
            : [],
    );
    const popularList = new ListColumns(() => popular);
    // The same album or artist on YouTube Music, which a local page opens, saves and shares. While it
    // isn't known there is nothing to save or share; playing, shuffling and Shortcuts work the same.
    const webId = $derived(isLocal ? album?.webId : id);
    const onWeb = $derived(!!webId && !api.isLocalId(webId));
    // An artist's own photo, once known, over the cover of one of their records.
    const picture = $derived(
        (isLocalArtist && (artist?.avatar ?? artist?.thumbnail)) || album?.thumbnail,
    );
    const nowId = $derived(playback.now?.videoId);

    /** An artist of the user's files opens on their own page, which has their whole discography and
     *  what the user has of them. "See all" there comes back here, to the files alone. */
    function moveToArtist(aid: string, found: AlbumPage | null | undefined): boolean {
        const web = found?.webId;
        if (aid !== id || !isLocalArtist || page.url.searchParams.has("own")) return false;
        if (!web || api.isLocalId(web) || !navigator.onLine) return false;
        const name = aid.slice(api.LOCAL_ARTIST_PREFIX.length);
        goto(`${artistHref(web)}?own=${encodeURIComponent(name)}`, { replaceState: true });
        return true;
    }
    /** How long an artist is looked for before the page opens with the files alone. */
    const LOOK_MS = 5000;

    async function load(aid: string) {
        const key = `album:${aid}`;
        const hit = getCached<AlbumPage>(key);
        if (moveToArtist(aid, hit)) return;
        if (hit) {
            album = hit;
            loading = filling = false;
        } else {
            const card = openedFrom(aid);
            loading = !card;
            filling = !!card;
            album = card && {
                title: card.title,
                thumbnail: card.thumbnail,
                artistRuns: card.artistRuns,
                items: [],
                inLibrary: false,
            };
        }
        let shown = !!hit;
        error = null;
        expanded = false;
        query = "";
        try {
            const asked = take(key, () => api.getAlbum(aid));
            const kept = hit ? null : await keptUntil(key, asked);
            if (kept && aid === id) {
                album = kept.data;
                loading = filling = false;
                shown = true;
            }
            const fresh = await asked;
            if (aid !== id) return; // superseded by navigation — drop the stale response
            // YouTube took this album down and re-released it (#797): open the new one at its own
            // address, so saving, sharing and Recently played all get the id that still works.
            if (fresh.movedTo) {
                putCached(`album:${fresh.movedTo}`, fresh);
                await goto(`/album/${encodeURIComponent(fresh.movedTo)}`, { replaceState: true });
                return;
            }
            if (moveToArtist(aid, fresh)) return;
            const done = complete(aid);
            if (isLocalArtist) {
                const found = await Promise.race([
                    done,
                    new Promise<null>((r) => setTimeout(() => r(null), LOOK_MS)),
                ]);
                if (aid !== id || moveToArtist(aid, found)) return;
            }
            // What the web had to add may be here already.
            if (!getCached<AlbumPage>(key)?.webId) {
                album = fresh;
                putCached(key, fresh);
            }
            loading = filling = false;
            await done;
        } catch (e) {
            if (aid !== id) return;
            if (!shown) error = String(e);
        } finally {
            if (aid === id) loading = filling = false;
        }
    }

    // A local page opens with what is on this computer, and the web fills in the rest.
    async function complete(aid: string): Promise<AlbumPage | null> {
        const local = aid.startsWith(api.LOCAL_ALBUM_PREFIX) || aid.startsWith(api.LOCAL_ARTIST_PREFIX);
        if (!local || !navigator.onLine) return null;
        const whole = await api.completeLocal(aid).catch(() => null);
        if (!whole) return null; // it is whole as it is
        putCached(`album:${aid}`, whole);
        if (aid === id) album = whole;
        return whole;
    }

    $effect(() => {
        if (id) load(id);
    });
    $effect(() => {
        const changed = () => {
            online = navigator.onLine;
            if (online) complete(id);
        };
        window.addEventListener("online", changed);
        window.addEventListener("offline", changed);
        return () => {
            window.removeEventListener("online", changed);
            window.removeEventListener("offline", changed);
        };
    });

    // A local track deleted off disk vanishes from the open page too, header count included: the
    // page is rebuilt from SQLite (already pruned) rather than patched, so nothing can go stale.
    // An album whose last file is gone has no page left to show — step back to the library.
    $effect(() => {
        const un = api.onLocalChanged(async (removed) => {
            if (!isLocal || !album) return;
            if (removed.includes(id)) return void goto("/library?tab=local");
            // Its row may go by the web's id, so the file's says nothing here: read the page again.
            await load(id);
            if (!album?.own?.length) goto("/library?tab=local");
        });
        return () => un.then((f) => f());
    });

    // This album as a card, for the sidebar's last-played sort and the Shortcuts grid.
    const asItem = (): BrowseItem => ({
        // A local artist opens this route too — it stays an artist on the Shortcuts grid, so the
        // tile keeps its circle (see browse.ts `hrefFor`).
        kind: isLocalArtist ? "artist" : "album",
        id,
        title: album?.title ?? "Album",
        subtitle: album?.artist,
        artistRuns: album?.artistRuns,
        thumbnail: album?.thumbnail,
        // Recently played keeps this object as the card it draws, so without the flag an album
        // played from its own page would lose the mark it has everywhere else.
        explicit: album?.explicit,
    });
    // The same card for what only YouTube Music can do: share it, save it, download it.
    const asWebItem = (): BrowseItem => ({
        ...asItem(),
        id: webId ?? id,
        thumbnail: /^https?:/.test(album?.thumbnail ?? "")
            ? album?.thumbnail
            : isLocal
              ? (items.find((s) => /^https?:/.test(s.thumbnail ?? ""))?.thumbnail ?? undefined)
              : album?.thumbnail,
    });
    const openWeb = () =>
        goto(isLocalArtist ? artistHref(webId!) : `/album/${encodeURIComponent(webId!)}`);

    // `start` indexes the rows on screen, which a filter narrows. The queue is always the whole
    // album: the search box finds a track, it doesn't decide what plays after it, so playing a
    // match has to leave the same queue behind as scrolling to that row would.
    function playAll(start: number | null) {
        if (!album) return;
        const at = start === null ? null : items.indexOf(shown[start]);
        playFrom(asItem(), items, at === -1 ? null : at, album.playlistId);
    }
    function radio() {
        if (isLocalArtist) {
            menuOpen = false;
            startRadio("artist", webId!, album?.title);
            return;
        }
        if (!album?.playlistId) return;
        menuOpen = false;
        startRadio("playlist", album.playlistId, album.title);
    }
    function shuffle() {
        if (!album || !items.length) return;
        menuOpen = false;
        // Real order + shuffle flag — the backend shuffles (fresh each time, restorable).
        playFrom(asItem(), items, null, album.playlistId, true);
    }
    let mixing = $state(false);
    async function smartMix() {
        if (mixing || !items.length || !album?.playlistId) return;
        mixing = true;
        try {
            await playSmartMix(asItem(), items, album.playlistId);
        } finally {
            mixing = false;
        }
    }
    // Saved on YouTube (signed in) or on this machine (signed out, and anything saved before the
    // user ever signed in). The button reads both, so a local save can't show as "Save to library"
    // while its tile sits in the library.
    const savedHere = $derived(isSaved(webId ?? id));
    const inLibrary = $derived((album?.inLibrary ?? false) || savedHere);

    // Signed in, saving an album is a "like" on its audio playlist: optimistic, the button flips now
    // and reverts if YouTube rejects it (mutating `album` updates the page cache, which holds this
    // same object). Signed out there is nobody to tell, so it goes in the local library instead.
    let savingLibrary = $state(false);
    // Saved or taken out on the phone or the TV while this page is open.
    $effect(() => {
        const off = api.onAlbumSaved((other) => {
            if (album && !savingLibrary && other.id === (webId ?? id)) album.inLibrary = other.on;
        });
        return () => void off.then((stop) => stop());
    });
    async function toggleLibrary() {
        const a = album;
        if (!a || savingLibrary) return;
        const next = !inLibrary;
        if (!auth.account?.signedIn || !a.playlistId) {
            toggleSaved(asWebItem());
            toast.success(next ? t('library.saved_to_library') : t('toasts.removed_from_library'));
            return;
        }
        // Signed in: YouTube owns it from here. The local row is kept in step rather than dropped,
        // so a card's ⋯ menu elsewhere shows the album as being in the library (and it still renders
        // offline); `noteLibrary` flags it synced, so nothing offers a local-only removal.
        if (a.inLibrary === next) {
            noteLibrary(asWebItem(), next);
            toast.success(next ? t('library.saved_to_library') : t('toasts.removed_from_library'));
            return; // YouTube already agrees; only the local row had to move
        }
        a.inLibrary = next;
        savingLibrary = true;
        try {
            await api.setAlbumSaved(a.playlistId, next, webId ?? id, a);
            noteLibrary(asWebItem(), next);
            toast.success(next ? t('library.saved_to_library') : t('toasts.removed_from_library'));
        } catch (e) {
            a.inLibrary = !next;
            toast.error(String(e));
        } finally {
            savingLibrary = false;
        }
    }

    function queue(next: boolean) {
        if (!album || !items.length) return;
        menuOpen = false;
        enqueue(items, next, album.title, album.continuation);
    }

    function saveToPlaylist() {
        if (!items.length) return;
        menuOpen = false;
        openAddManyToPlaylist(items);
    }

    // A shelf's "See all" opens the same grid route the artist page uses.
    function showMore(s: { title: string; moreBrowseId?: string; moreParams?: string }) {
        const q = new URLSearchParams({ id: s.moreBrowseId!, title: s.title });
        if (s.moreParams) q.set("params", s.moreParams);
        if (isLocalArtist) q.set("artist", webId!);
        goto(`/list?${q.toString()}`);
    }
</script>

{#if loading}
    <div class="flex h-full items-center justify-center"><AuraLoader /></div>
{:else if error}
    <div class="p-6"><ErrorState message={error} onRetry={() => load(id)} /></div>
{:else if album}
    <!-- Header with the blurred album cover as a hero backdrop -->
    <div class="page-hero content-in relative overflow-hidden">
        <!-- The wash and its fade share one layer (`art-wash` on the wrapper): see HomeHero. -->
        <div class="art-wash absolute inset-0 overflow-hidden">
            {#if picture}
                <!-- Blurred backdrop: blur-2xl destroys any detail a bigger source would carry, so
                     ask for the smallest thing that still reads as the cover's colours. -->
                <img
                    src={thumb(picture, 96)}
                    alt=""
                    class="absolute inset-0 h-full w-full scale-110 object-cover opacity-50 blur-2xl"
                />
            {/if}
            <div
                class="absolute inset-0 bg-gradient-to-t from-background via-background/75 to-background/40"
            ></div>
        </div>

        <div class="relative flex flex-col xl:flex-row xl:items-end">
        <div class="relative flex min-w-0 flex-1 flex-col gap-5 p-6 pt-10">
            <div class="flex items-end gap-5">
                <!-- Inline width/height so the size holds even against a stale dev-server CSS that -->
                <!-- hasn't regenerated a newly-used spacing utility (would fall back to intrinsic size). -->
                {#if picture}
                    <img
                        src={thumb(picture, 400)}
                        alt=""
                        onerror={coverMissed}
                        style="width:11rem;height:11rem"
                        class="shrink-0 rounded-xl object-cover shadow-2xl"
                    />
                {:else}
                    <div
                        style="width:11rem;height:11rem"
                        class="shrink-0 rounded-xl shadow-2xl"
                    >
                        <CoverFallback />
                    </div>
                {/if}
                <div class="min-w-0">
                        <div
                            class="text-xs font-semibold uppercase tracking-wide text-muted-foreground"
                        >
                            {album.subtitle ?? "Album"}
                        </div>
                        <h1
                            class="mt-1 font-heading text-4xl font-bold tracking-tight drop-shadow"
                        >
                            {album.title ?? "Album"}
                        </h1>
                        {#if isLocalArtist && album.title}
                            <FollowMark name={album.title} class="mt-1 text-sm" />
                        {/if}
                        <div
                            class="mt-2 flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-muted-foreground"
                        >
                            {#if album.explicit}
                                <ExplicitIcon class="h-4 w-4 shrink-0" />
                            {/if}
                            {#if album.artist}
                                <span
                                    class="flex items-center gap-1.5 font-medium text-foreground"
                                >
                                    {#if album.artistThumbnail}
                                        <img
                                            src={album.artistThumbnail}
                                            alt=""
                                            class="h-5 w-5 rounded-full object-cover"
                                        />
                                    {/if}
                                    <ArtistLine
                                        runs={album.artistRuns}
                                        text={album.artist}
                                    />
                                </span>
                            {/if}
                            {#if album.secondSubtitle}
                                {#if album.artist}<span class="text-muted-foreground/60">•</span>{/if}
                                <span>{album.secondSubtitle}</span>
                            {/if}
                        </div>
                    </div>
                </div>

                {#if album.description}
                    <div class="max-w-2xl">
                        <p
                            class="text-sm text-foreground/80 {expanded
                                ? ''
                                : 'line-clamp-2'}"
                        >
                            {album.description}
                        </p>
                        <button
                            class="mt-1 cursor-pointer text-xs font-semibold uppercase text-muted-foreground hover:text-foreground"
                            onclick={() => (expanded = !expanded)}
                        >
                            {expanded ? t("common.less") : t("common.more")}
                        </button>
                    </div>
                {/if}

                <!-- Controls -->
                <div class="relative flex flex-wrap items-center gap-3 whitespace-nowrap" inert={filling}>
                    <button
                        class="flex cursor-pointer items-center gap-2 rounded-full text-foreground bg-primary px-6 py-2.5 text-sm font-semibold transition hover:opacity-90 disabled:opacity-50"
                        onclick={() => playAll(null)}
                        disabled={!items.length}
                    >
                        <HugeiconsIcon icon={PlayIcon} class="h-4 w-4" /> {t("player.play")}
                    </button>
                    <button
                        class="flex cursor-pointer items-center gap-2 rounded-full border px-5 py-2.5 text-sm font-semibold transition hover:bg-accent/10 disabled:opacity-50"
                        onclick={shuffle}
                        disabled={!items.length}
                    >
                        <HugeiconsIcon icon={ShuffleIcon} class="h-4 w-4" /> {t("common.shuffle")}
                    </button>
                    {#if onWeb && album.playlistId}
                        <button
                            class="flex h-10 w-10 cursor-pointer items-center justify-center rounded-full border text-muted-foreground transition hover:bg-accent/10 hover:text-foreground disabled:opacity-50"
                            onclick={smartMix}
                            disabled={!items.length || !album.playlistId || mixing}
                            aria-label={t("discover.mix.name")}
                            title="{t('discover.mix.name')}: {t('discover.mix.desc')}"
                        >
                            <HugeiconsIcon
                                icon={SparklesIcon}
                                class="h-4 w-4 {mixing ? 'animate-pulse' : ''}"
                            />
                        </button>
                    {/if}
                    {#if isLocal && onWeb}
                        <button
                            class="flex cursor-pointer items-center gap-2 rounded-full border px-5 py-2.5 text-sm font-semibold transition hover:bg-accent/10"
                            onclick={openWeb}
                        >
                            <HugeiconsIcon icon={isLocalArtist ? UserListIcon : Vynil02Icon} class="h-4 w-4" />
                            {t("local.view_online")}
                        </button>
                    {/if}
                    <!-- Everything YouTube Music has is savable, signed in or not. -->
                    {#if onWeb && !isLocalArtist}
                        <!-- Just its icon where there is one button more, so that they stay on one line. -->
                        <button
                            class="flex cursor-pointer items-center gap-2 rounded-full border py-2.5 text-sm font-semibold transition hover:bg-accent/10 disabled:opacity-50 {isLocal
                                ? 'h-10 w-10 justify-center'
                                : 'px-5'}"
                            title={inLibrary ? t("library.in_library") : t("library.save_to_library")}
                            aria-label={inLibrary ? t("library.in_library") : t("library.save_to_library")}
                            class:border-primary={inLibrary}
                            class:text-primary={inLibrary}
                            onclick={toggleLibrary}
                            disabled={savingLibrary}
                        >
                            <!-- altIcon/showAlt, not a ternary: `icon` is read once at mount. -->
                            <HugeiconsIcon
                                icon={BookmarkAdd02Icon}
                                altIcon={BookmarkCheck02Icon}
                                showAlt={inLibrary}
                                class="h-4 w-4"
                            />
                            {#if !isLocal}
                                {inLibrary ? t("library.in_library") : t("library.save_to_library")}
                            {/if}
                        </button>
                    {/if}
                    {#if onWeb && !isLocalArtist && (!isLocal || missing.length)}
                        <!-- On a local album, what is missing from it. -->
                        <button
                            class="flex h-10 w-10 cursor-pointer items-center justify-center rounded-full border text-muted-foreground transition hover:bg-accent/10 hover:text-foreground"
                            onclick={() =>
                                isLocal
                                    ? openDownload(missing, album?.title ?? "")
                                    : downloadItem(asItem())}
                            title={isLocal ? t("local.download_missing") : t("downloads.action")}
                            aria-label={isLocal ? t("local.download_missing") : t("downloads.action")}
                        >
                            <HugeiconsIcon icon={Download04Icon} class="h-5 w-5" />
                        </button>
                    {/if}
                    {#if isLocal}
                        <OwnKeep
                            ask={{ source: "cloud", view: "songs", [isLocalArtist ? "artist" : "album"]: id }}
                        />
                    {/if}
                    <TrackSelectButton
                        {selection}
                        class="flex h-10 w-10 cursor-pointer items-center justify-center rounded-full border transition hover:bg-accent/10 hover:text-foreground"
                    />
                    <button
                        class="flex h-10 w-10 cursor-pointer items-center justify-center rounded-full border text-muted-foreground transition hover:bg-accent/10 hover:text-foreground"
                        onclick={openMenu}
                        aria-label={t("a11y.more_options")}
                    >
                        <HugeiconsIcon icon={MoreVerticalIcon} class="h-5 w-5" />
                    </button>
                    <ShuffleCount sourceId={album.playlistId} items={items} />

                    {#if menuOpen}
                        <!-- Moved to <body>: the header clips its overflow, and a menu opened from the
                             bottom of it would be cut off. -->
                        <button
                            class="fixed inset-0 z-40 cursor-default"
                            onclick={() => (menuOpen = false)}
                            oncontextmenu={(e) => {
                                e.preventDefault();
                                menuOpen = false;
                            }}
                            aria-label={t("a11y.close_menu")}
                            {@attach toBody}
                        ></button>
                        <div
                            class="fixed z-50 min-w-48 animate-in rounded-lg border bg-popover p-1 text-popover-foreground shadow-xl duration-150 fade-in-0 zoom-in-95"
                            style={anchor.style}
                            {@attach toBody}
                            data-glass="menu"
                            {@attach fitMenu(anchor)}
                        >
                            <button
                                class="flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-accent/10"
                                onclick={() => queue(true)}
                            >
                                <HugeiconsIcon
                                    icon={ArrowUpNarrowWideIcon}
                                    class="h-4 w-4"
                                /> {t("player.play_next")}
                            </button>
                            <button
                                class="flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-accent/10"
                                onclick={() => queue(false)}
                            >
                                <HugeiconsIcon
                                    icon={ArrowDownWideNarrowIcon}
                                    class="h-4 w-4"
                                /> {t("player.add_to_queue")}
                            </button>
                            <!-- The album's audio playlist is what a radio seeds from; an album page
                                 without one (rare) has nothing to ask YouTube for. -->
                            {#if onWeb && (album.playlistId || isLocalArtist)}
                                <button
                                    class="flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-accent/10"
                                    onclick={radio}
                                >
                                    <HugeiconsIcon
                                        icon={Radio02Icon}
                                        class="h-4 w-4"
                                    /> {t("player.start_radio")}
                                </button>
                            {/if}
                            <!-- A local album too: files can go in a playlist on this machine. -->
                            <button
                                class="flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-accent/10"
                                onclick={saveToPlaylist}
                            >
                                <HugeiconsIcon
                                    icon={PlayListAddIcon}
                                    class="h-4 w-4"
                                /> {t("player.save_to_playlist")}
                            </button>
                            <button
                                class="flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-accent/10"
                                onclick={() => {
                                    menuOpen = false;
                                    addPick(asItem());
                                }}
                            >
                                <HugeiconsIcon
                                    icon={DashboardSquare02Icon}
                                    class="h-4 w-4"
                                /> {t("home.add_shortcut")}
                            </button>
                            {#if onWeb}
                                <button
                                    class="flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-accent/10"
                                    onclick={() => {
                                        menuOpen = false;
                                        openShare(asWebItem());
                                    }}
                                >
                                    <HugeiconsIcon
                                        icon={Share08Icon}
                                        class="h-4 w-4"
                                    /> {t("player.share")}
                                </button>
                            {/if}
                        </div>
                    {/if}
                </div>
            </div>
            <!-- The search box, and what is known of the album under it. -->
            <div class="flex flex-col gap-4 px-6 pb-6 xl:w-[30rem] xl:shrink-0 xl:self-stretch xl:pl-0 xl:pt-6">
                <div class="absolute right-6 top-[calc(1.5rem+var(--chrome-top,0px))] z-10 xl:static xl:self-end">
                    <TrackFilter bind:value={query} placeholder={t(isLocalArtist ? "common.search_this_list" : "common.search_this_album")} />
                </div>
                <!-- Counts of songs, and a search by year: both wait for them. -->
                {#if !filling}
                    <AlbumFacts {id} {album} {items} {genre} released={facts?.released} />
                {/if}
            </div>
        </div>
        </div>

        <!-- Numbered track list -->
        <div class="content-in p-6 pt-2">
            <TrackSelectionBar {selection} from={album.title} />
            {#if shown.length}
                <!-- Its width decides which columns fit (`fitColumns`). -->
                <div bind:clientWidth={list.px}>
                    <TrackColumns available={list.available} columns={list.shown} selecting={selection.active} />
                    {#each shown as item, i (JSON.stringify([item.video_id, i]))}
                        <TrackRow
                            song={item}
                            {selection}
                            selectionKey={selection.visibleKeys[i]}
                            index={i}
                            hideThumb
                            columns={list.shown}
                            genre={facts?.genre}
                            active={item.video_id === nowId}
                            onplay={() => playAll(i)}
                            onAdd={() => openAddManyToPlaylist([item])}
                            note={isLocal && !isLocalArtist && missing.length && own.has(item.video_id)
                                ? t("local.on_this_computer")
                                : undefined}
                        />
                    {/each}
                </div>
            {:else if filling}
                <div class="space-y-1" aria-busy="true">
                    {#each Array(8) as _, i (i)}<TrackRowSkeleton hideThumb />{/each}
                </div>
            {:else}
                <p class="p-4 text-sm text-muted-foreground">
                    {query.trim()
                        ? t("library.no_matching_tracks", { query: query.trim() })
                        : t("library.empty_album")}
                </p>
            {/if}
        </div>

    <!-- Who made it, other versions of this release, and what sits near it. -->
    {#if artist || shelves.length}
        <div class="flex flex-col gap-8 px-6 pb-8">
            {#if popular.length}
                <section>
                    <SectionHeading title={t("artist.top_songs")} />
                    <div bind:clientWidth={popularList.px}>
                        <TrackColumns available={popularList.available} columns={popularList.shown} numbered={false} sticky={false} />
                        {#each popular as song, i (song.video_id + i)}
                            <TrackRow
                                {song}
                                columns={popularList.shown}
                                active={song.video_id === nowId}
                                onplay={() => playFrom(asItem(), popular, i)}
                                onAdd={() => openAddManyToPlaylist([song])}
                            />
                        {/each}
                    </div>
                </section>
            {/if}
            {#if artist}
                <!-- An artist's records are its shelves below. -->
                <AlbumPanel {album} {artist} others={isLocalArtist ? [] : others} />
            {/if}
            <Shelves sections={shelves} />
        </div>
    {/if}
{/if}
