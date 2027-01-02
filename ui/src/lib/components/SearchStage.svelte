<script lang="ts" module>
	import type { BrowseItem } from '$lib/api';
	import type { SearchStage } from '$lib/searchstage';
	import type { Typeahead } from '$lib/typeahead.svelte';

	/** One stop of the arrow keys. */
	export type StageRow = { item: BrowseItem } | { text: string };

	/** In the order they are drawn, which is the order the arrows walk. */
	export function stageRows(stage: SearchStage | null, queries: Typeahead['queries']): StageRow[] {
		const words = queries.map((q) => ({ text: q.text }));
		if (!stage) return words;
		const music = [...stage.songs, ...stage.albums, ...stage.lists];
		return [{ item: stage.hero }, ...words, ...music.map((item) => ({ item }))];
	}
</script>

<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// What the search field opens while a search is typed: the best match as a photo the height of the
	// panel, the completions as pills, and the artist's songs, albums and playlists with their covers.
	// While there are only words (YouTube Music did not answer) the first one that has a photo stands
	// in for the best match, and the rest are rows.
	//
	// The focus stays in the field: the arrows, Enter and Escape are SearchSuggest's.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { HistoryIcon, PlayIcon, Search01Icon } from '@hugeicons/core-free-icons';
	import PlaylistCover from './PlaylistCover.svelte';
	import CoverFallback from './CoverFallback.svelte';
	import ExplicitIcon from './ExplicitIcon.svelte';
	import PlayBadge from './PlayBadge.svelte';
	import SuggestionRow from './SuggestionRow.svelte';
	import { Skeleton } from '$lib/components/ui/skeleton';
	import { artworkAccent } from '$lib/artcolor';
	import { asSong, rowMeta } from '$lib/browse';
	import { coverMissed } from '$lib/cover';
	import { thumb } from '$lib/thumb';
	import { dropCover, seekCover, songPicture } from '$lib/songcover.svelte';
	import { t } from '$lib/i18n.svelte';

	let {
		found,
		stage,
		active,
		onchoose,
		onplay,
		onsearch,
		onhover
	}: {
		found: Typeahead;
		stage: SearchStage | null;
		/** Index into `stageRows`, -1 for none. */
		active: number;
		onchoose: (item: BrowseItem) => void;
		onplay: (item: BrowseItem) => void;
		onsearch: (text: string) => void;
		/** The pointer is on a row; the item, if it is one. */
		onhover: (item?: BrowseItem) => void;
	} = $props();

	const queries = $derived(found.queries);
	const songsAt = $derived(1 + queries.length);
	const albumsAt = $derived(songsAt + (stage?.songs.length ?? 0));
	const listsAt = $derived(albumsAt + (stage?.albums.length ?? 0));
	const music = $derived(!!stage && stage.songs.length + stage.albums.length + stage.lists.length > 0);

	const lead = $derived.by(() => {
		if (stage) return { title: stage.hero.title, url: songPicture(stage.hero.kind === 'song' ? stage.hero.id : undefined, stage.hero.thumbnail), artist: stage.hero.kind === 'artist' };
		const q = queries.find((q) => found.picture(q));
		const pic = q && found.picture(q);
		return pic ? { title: q.text, url: pic.url, artist: pic.artist } : null;
	});
	const photo = $derived(thumb(lead?.url, 720));
	let missed = $state<string>();
	const src = $derived(photo && missed !== photo ? photo : lead?.url);

	// The panel takes a little of the picture's colour. A cover the page can't read leaves it as it is.
	let tint = $state<string | null>(null);
	$effect(() => {
		const url = thumb(lead?.url, 96);
		tint = null;
		if (!url) return;
		let gone = false;
		artworkAccent(url)
			.then((c) => {
				if (!gone) tint = c;
			})
			.catch(() => {});
		return () => (gone = true);
	});

	const lists = $derived(
		stage?.lists[0]?.kind === 'artist' ? t('common.artists') : t('common.playlists')
	);
	const size = $derived(
		(lead?.title.length ?? 0) > 26
			? 'text-2xl'
			: (lead?.title.length ?? 0) > 11
				? 'text-4xl'
				: 'text-5xl'
	);
	let root: HTMLElement;
	$effect(() => {
		if (active < 0) return;
		root.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' });
	});
	const hold = (e: Event) => e.preventDefault();
</script>

{#snippet cover(item: BrowseItem, px: number)}
	{#if item.kind === 'playlist'}
		<PlaylistCover {item} {px} />
	{:else if item.thumbnail}
		<img
			src={thumb(item.thumbnail, 400)}
			alt=""
			draggable="false"
			onerror={coverMissed}
			class="h-full w-full object-cover"
		/>
	{:else}
		<div class="grid h-full w-full place-items-center bg-muted"><CoverFallback /></div>
	{/if}
{/snippet}

{#snippet cards(items: BrowseItem[], from: number, title: string, columns: string)}
	<section class="min-w-0">
		<h3 class="mb-2 text-sm font-bold">{title}</h3>
		<div class="grid gap-3 {columns}">
			{#each items as item, i (item.id)}
				<!-- svelte-ignore a11y_click_events_have_key_events -->
				<div
					role="option"
					tabindex="-1"
					aria-selected={from + i === active}
					class="group min-w-0 cursor-pointer"
					onmousedown={hold}
					onmouseenter={() => onhover(item)}
					onclick={() => onchoose(item)}
				>
					<div
						class="aspect-square overflow-hidden group-hover:brightness-110 {item.kind ===
						'artist'
							? 'rounded-full'
							: 'rounded-xl'} {from + i === active
							? 'ring-2 ring-primary ring-offset-2 ring-offset-popover'
							: ''}"
					>
						{@render cover(item, 120)}
					</div>
					<div
						{@attach fitName(item.title)}
						class="mt-1.5 [overflow-wrap:anywhere] text-[0.8125rem] font-semibold {item.kind === 'artist'
							? 'text-center'
							: ''}"
					>
						{item.title}
					</div>
					{#if item.kind !== 'artist' && item.subtitle}
						<div class="truncate text-xs text-muted-foreground">{item.subtitle}</div>
					{/if}
				</div>
			{/each}
		</div>
	</section>
{/snippet}

<!-- Wide, only the music scrolls: the best match and its play button stay in view. -->
<div bind:this={root} class="relative flex min-h-0 flex-1 flex-col @container">
	{#if tint}
		<div
			class="pointer-events-none absolute inset-0"
			style="background:radial-gradient(120% 90% at 100% 0%, color-mix(in srgb, {tint} 24%, transparent), transparent 70%)"
			aria-hidden="true"
		></div>
	{/if}
	<div
		class="relative flex min-h-0 flex-1 flex-col overflow-y-auto @2xl:min-h-[24rem] @2xl:flex-row @2xl:overflow-hidden"
	>
		{#if lead}
			<!-- Masked at the side, not painted over: the panel behind it can be glass, with no colour of its
			     own to fade to. It is one picture, there only while the panel is open. -->
			<!-- svelte-ignore a11y_click_events_have_key_events -->
			<div
				role="option"
				tabindex="-1"
				aria-selected={!!stage && active === 0}
				class="group relative isolate h-56 shrink-0 cursor-pointer overflow-hidden @2xl:h-auto @2xl:w-[38%]"
				onmousedown={hold}
				onmouseenter={() => onhover(stage?.hero)}
				onclick={() => (stage ? onchoose(stage.hero) : onsearch(lead.title))}
			>
				<div class="absolute inset-0 -z-10 @2xl:mask-r-from-60%">
					{#if src}
						{#key src}
							<img
								{src}
								alt=""
								draggable="false"
								class="absolute inset-0 h-full w-full object-cover object-[center_20%] transition-transform duration-500 group-hover:scale-[1.03]"
								onload={() => stage?.hero.kind === 'song' && seekCover(asSong(stage.hero))}
								onerror={() => {
									if (missed === photo) dropCover(stage?.hero.id);
									missed = photo;
								}}
							/>
						{/key}
					{:else}
						<CoverFallback class="absolute inset-0" />
					{/if}
					<div
						class="absolute inset-0 bg-gradient-to-b from-transparent from-30% via-black/60 via-70% to-black/85"
					></div>
				</div>
				<div class="absolute inset-x-6 bottom-6">
					{#if stage}
						<p class="text-xs font-bold uppercase tracking-wider text-primary">
							{t('common.top_result')}
						</p>
					{/if}
					<h2
						{@attach fitName(lead.title, 3)}
						class="text-balance break-words font-heading font-extrabold leading-[1.05] tracking-[-0.04em] {size} {stage &&
						active === 0
							? 'text-primary'
							: ''}"
					>
						{lead.title}
					</h2>
					{#if stage}
						<p class="mt-1 truncate text-sm text-muted-foreground">{rowMeta(stage.hero)}</p>
						<div class="mt-4 flex items-center gap-4">
							<PlayBadge
								label={t('a11y.play_item', { title: stage.hero.title })}
								class="h-18 w-18"
								onclick={() => onplay(stage.hero)}
							/>
							<span class="text-sm font-semibold">
								{stage.hero.kind === 'artist' ? t('common.radio') : t('player.play')}
							</span>
						</div>
					{/if}
				</div>
			</div>
		{/if}
		<div
			class="flex min-w-0 shrink-0 flex-col gap-4 p-5 @2xl:flex-1 @2xl:shrink @2xl:overflow-y-auto @2xl:overflow-x-hidden"
		>
			{#if queries.length}
				{#if music || found.pageLoading}
					<div class="rail -mx-5 flex shrink-0 gap-2 overflow-x-auto px-5">
						{#each queries as q, i (q.text)}
							{@const pic = found.picture(q)}
							<button
								type="button"
								role="option"
								tabindex="-1"
								aria-selected={i + 1 === active}
								class="flex h-10 max-w-64 shrink-0 cursor-pointer items-center gap-2 rounded-full pl-1.5 pr-4 text-sm transition-colors {i +
									1 ===
								active
									? 'bg-primary/20 ring-1 ring-inset ring-primary'
									: 'bg-foreground/8 hover:bg-foreground/15'}"
								onmousedown={hold}
								onmouseenter={() => onhover()}
								onclick={() => onsearch(q.text)}
							>
								<span class="grid h-7 w-7 shrink-0 place-items-center overflow-hidden rounded-full">
									{#if pic}
										<img
											src={thumb(pic.url, 96)}
											alt=""
											draggable="false"
											onerror={coverMissed}
											class="h-full w-full object-cover"
										/>
									{:else}
										<HugeiconsIcon icon={Search01Icon} class="h-4 w-4 text-muted-foreground" />
									{/if}
								</span>
								<span class="truncate">{q.text}</span>
								{#if q.history}
									<HugeiconsIcon icon={HistoryIcon} class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
								{/if}
							</button>
						{/each}
					</div>
				{:else}
					<div class="-mx-2 grid shrink-0 grid-cols-1">
						{#each queries as q, i (q.text)}
							{@const row = stage ? i + 1 : i}
							<button
								type="button"
								role="option"
								tabindex="-1"
								aria-selected={row === active}
								class="flex w-full cursor-pointer items-center gap-3 rounded-xl px-2 py-1.5 text-left transition-colors {row ===
								active
									? 'bg-primary/20 ring-1 ring-inset ring-primary'
									: 'hover:bg-foreground/8'}"
								onmousedown={hold}
								onmouseenter={() => onhover()}
								onclick={() => onsearch(q.text)}
							>
								<SuggestionRow text={q.text} history={q.history} picture={found.picture(q)} />
							</button>
						{/each}
					</div>
				{/if}
			{/if}
			{#if stage?.songs.length}
				<section class="shrink-0">
					<h3 class="mb-1 text-sm font-bold">{t('common.songs')}</h3>
					<div class="-mx-2 grid shrink-0 grid-cols-1">
						{#each stage.songs as item, i (item.id)}
							<!-- A div, not a button: `ctxHost` treats a nested <button> as its own thing and would
							     leave every row without a right-click menu. -->
							<!-- svelte-ignore a11y_click_events_have_key_events -->
							<div
								role="option"
								tabindex="-1"
								aria-selected={songsAt + i === active}
								class="group flex cursor-pointer items-center gap-3 rounded-xl px-2 py-1.5 transition-colors {songsAt +
									i ===
								active
									? 'bg-primary/20 ring-1 ring-inset ring-primary'
									: 'hover:bg-foreground/8'}"
								onmousedown={hold}
								onmouseenter={() => onhover(item)}
								onclick={() => onchoose(item)}
							>
								<div class="relative h-11 w-11 shrink-0 overflow-hidden rounded-lg">
									{@render cover(item, 48)}
									<div
										class="absolute inset-0 grid place-items-center bg-black/50 text-primary invisible group-hover:visible"
									>
										<HugeiconsIcon icon={PlayIcon} class="h-5 w-5 fill-current" />
									</div>
								</div>
								<div class="min-w-0 flex-1">
									<div class="text-sm font-semibold [overflow-wrap:anywhere]" {@attach fitName(item.title)}>{item.title}</div>
									<div class="flex items-center gap-1 text-xs text-muted-foreground">
										{#if item.explicit}<ExplicitIcon class="h-3 w-3 shrink-0" />{/if}
										<span class="truncate">{item.subtitle}</span>
									</div>
								</div>
								{#if item.duration}
									<span class="text-xs tabular-nums text-muted-foreground">{item.duration}</span>
								{/if}
							</div>
						{/each}
					</div>
				</section>
			{:else if found.pageLoading}
				<div class="grid gap-3" aria-hidden="true">
					{#each Array(4) as _, i (i)}
						<div class="flex items-center gap-3">
							<Skeleton class="h-11 w-11 shrink-0 rounded-lg" />
							<div class="flex-1">
								<Skeleton class="h-3 w-40 rounded" />
								<Skeleton class="mt-2 h-2.5 w-24 rounded" />
							</div>
						</div>
					{/each}
				</div>
			{/if}
			{#if stage && (stage.albums.length || stage.lists.length)}
				<div
					class="grid shrink-0 gap-5 {stage.albums.length && stage.lists.length
						? '@2xl:grid-cols-[3fr_2fr]'
						: ''}"
				>
					{#if stage.albums.length}
						{@render cards(
							stage.albums,
							albumsAt,
							t('common.albums'),
							stage.lists.length ? 'grid-cols-3' : 'grid-cols-5'
						)}
					{/if}
					{#if stage.lists.length}
						{@render cards(
							stage.lists,
							listsAt,
							lists,
							stage.albums.length ? 'grid-cols-3 @2xl:grid-cols-2' : 'grid-cols-5'
						)}
					{/if}
				</div>
			{:else if found.pageLoading}
				<div class="grid grid-cols-5 gap-3" aria-hidden="true">
					{#each Array(5) as _, i (i)}<Skeleton class="aspect-square rounded-xl" />{/each}
				</div>
			{/if}
		</div>
	</div>
</div>
