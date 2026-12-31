<script lang="ts">
	import { onMount, untrack } from 'svelte';
	import { flip } from 'svelte/animate';
	import { cubicOut } from 'svelte/easing';
	import { fade, fly } from 'svelte/transition';
	import { calm } from '$lib/calm.svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { ArrowTurnBackwardIcon,
		InfinityIcon,
		SquareLock02Icon,
		SquareUnlock02Icon
	} from '@hugeicons/core-free-icons';
	import TrackRow from '$lib/components/TrackRow.svelte';
	import QueueSteering from '$lib/components/QueueSteering.svelte';
	import SuggestionMark from '$lib/components/discover/SuggestionMark.svelte';
	import NowPlayingPill from '$lib/components/NowPlayingPill.svelte';
	import { Button } from '$lib/components/ui/button';
	import { Switch } from '$lib/components/ui/switch';
	import * as api from '$lib/api';
	import {
		canMove,
		followPlaying,
		formatLeft,
		moveTarget,
		queueLeft,
		queueView,
		type QueueRow
	} from '$lib/queue';
	import { blockWindows, fullWindow, type RowWindow } from '$lib/rows';
	import { rowScroller } from '$lib/rows.svelte';
	import { dragScroll, QUEUE_ROW_MIME } from '$lib/dnd';
	import { expectVideo, playback, prefs, setAutoplay, setQueueLocked, toast, openAddToPlaylist } from '$lib/player.svelte';
	import { reasonText } from '$lib/hidden.svelte';
	import { appearance } from '$lib/theme.svelte';
	import { currentLocale, t } from '$lib/i18n.svelte';


	// The playing row can't be removed (backend guards it too).

	// --- drag to reorder ---------------------------------------------------------------------
	// Upcoming rows only: the playing track and what came before it stay put (the backend clamps to
	// the same range). `dropAt` is the queue index the dragged row goes *in front of*.
	let dragFrom = $state<number | null>(null);
	let dropAt = $state<number | null>(null);
	const canDrag = (i: number) => canMove(i, playback.queue.currentIndex, prefs.queueLocked);

	function onDragStart(e: DragEvent, i: number) {
		if (!e.dataTransfer) return;
		// Our own type, so a card dragged in from a page (`ITEM_MIME`) can't be read as a row index.
		e.dataTransfer.setData(QUEUE_ROW_MIME, String(i));
		e.dataTransfer.effectAllowed = 'move';
		dragFrom = i;
	}

	function onDragOver(e: DragEvent, i: number) {
		if (dragFrom === null || !e.dataTransfer?.types.includes(QUEUE_ROW_MIME)) return;
		e.preventDefault(); // without this the drop never fires
		e.dataTransfer.dropEffect = 'move';
		const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
		dropAt = e.clientY < r.top + r.height / 2 ? i : i + 1;
	}

	function onDrop() {
		const to = dragFrom !== null && dropAt !== null ? moveTarget(dragFrom, dropAt) : null;
		if (to !== null) api.moveInQueue(dragFrom!, to);
		dragFrom = null;
		dropAt = null;
	}

	// Why Aura chose each of its songs. Asked again when the list changes: that is when it chose.
	let reasons = $state.raw<Record<string, api.QueueReason>>({});
	$effect(() => {
		if (!playback.queue.items.some((i) => i.autoplay)) return;
		api.queueReasons()
			.then((r) => (reasons = r))
			.catch(() => {});
	});

	// One list in play order, autoplay's continuation under its own divider (`queue.ts`).
	const view = $derived(queueView(playback.queue));
	/** A song the smart mix brought in is not brought for that list again. */
	function remove(item: api.SongItem, index: number) {
		const list = playback.queue.sourceId;
		if (item.suggested != null && list)
			api.suggestionRejected(list, item.video_id).catch(() => {});
		return api.removeFromQueue(index);
	}
	/** The smart mix still has suggestions coming up. */
	const suggestions = $derived(
		playback.queue.items.some((s, i) => s.suggested != null && i > playback.queue.currentIndex)
	);
	// The tail of the queue, for the one drop position no row can mark from its own top edge.
	const lastIndex = $derived((view.autoplay.at(-1) ?? view.rows.at(-1))?.i ?? -1);

	// Playing a playlist queues the whole playlist, so this list can be handed five figures of rows
	// the moment it opens, at roughly 165 KB of web-process memory each (`rows.ts`). Past a couple
	// of hundred it renders only what is near the viewport, and drops the reorder animation (flip
	// measures against the viewport, so it would fight the scroll).
	const WINDOW_ABOVE = 200;
	const sc = rowScroller();
	// `blockWindows` charges each block a heading. Only the autoplay block draws one; the extra
	// 40px on the first shifts which slice is picked, never where a row lands, and the overscan
	// absorbs it.
	const counts = $derived([view.rows.length, view.autoplay.length]);
	// A shorter list opens windowed too, and gets the rest of its rows once the browser is idle:
	// the player view mounts this as it opens, and a hundred rows nobody sees yet were a quarter of
	// that click's script.
	let whole = $state(untrack(() => playback.queue.items.length) <= 30);
	$effect(() => {
		if (whole) return;
		let idle = 0;
		const timer = setTimeout(() => {
			if ('requestIdleCallback' in window) idle = requestIdleCallback(() => (whole = true));
			else whole = true; // WebKit
		}, 700);
		return () => {
			clearTimeout(timer);
			if (idle) cancelIdleCallback(idle);
		};
	});
	const windowed = $derived(!whole || playback.queue.items.length > WINDOW_ABOVE);
	const wins = $derived(
		windowed
			? blockWindows(sc.scrollTop, sc.viewportPx, counts, sc.rowPx)
			: counts.map(fullWindow)
	);

	let el: HTMLElement;
	/** Where row 0 sits in the scroll content, px: the scroller's `pt-1`. Every row is `sc.rowPx`
	 *  tall, rendered or not (the window pads the rest), so row `i` is at `ROW0 + i * sc.rowPx`. */
	const ROW0 = 4;

	/** The playing row at the top, with what plays next under it. `smooth` glides there, after a
	 *  jump to within a screen of it: gliding past five thousand rows would draw every one. */
	function toPlaying(smooth = false) {
		if (!el?.isConnected) return;
		const top = playback.queue.currentIndex * sc.rowPx;
		if (!smooth || calm.current) {
			el.scrollTop = top;
			return;
		}
		const gap = el.scrollTop - top;
		if (Math.abs(gap) > 2 * el.clientHeight) el.scrollTop = top + Math.sign(gap) * el.clientHeight;
		el.scrollTo({ top, behavior: 'smooth' });
	}

	// The playing row is off screen: a pill offers the way back. Arithmetic on what the windowing
	// already tracks per scroll, so it costs no layout read.
	const playingY = $derived(ROW0 + playback.queue.currentIndex * sc.rowPx);
	const away = $derived(
		view.rows.length > 0 &&
			sc.viewportPx > 0 &&
			dragFrom === null &&
			(playingY + sc.rowPx <= sc.scrollTop || playingY >= sc.scrollTop + sc.viewportPx)
	);
	const awayAbove = $derived(playingY < sc.scrollTop);

	// "12 songs left · 48 min": what plays before the queue ends or autoplay takes over.
	const left = $derived(queueLeft(view, playback.queue.currentIndex));
	const leftLabel = $derived(
		left.count
			? [
					left.count === 1
						? t('player.songs_left_one')
						: t('player.songs_left', { count: left.count }),
					formatLeft(left.secs, currentLocale.id)
				]
					.filter(Boolean)
					.join(' · ')
			: ''
	);

	// How rows come and go: a fade and a few px of travel for an add, a fade for a removal, while
	// `flip` slides the rest into place. Only for a small edit to the same queue (an add, a removal,
	// autoplay topping up or switched off). A new queue would fade hundreds of rows at once, a
	// windowed list mounts and drops rows as it scrolls, and a skip adds nothing. Read by the
	// transitions when they start, which is after this has run for the same change. Not $state:
	// nothing should re-render because of it. `flip` is how long a reordered row slides for.
	const motion = {
		rows: 0,
		flip: untrack(() => playback.queue.items.length) > WINDOW_ABOVE ? 0 : 200
	};
	// Svelte's own `fly`/`fade` read getComputedStyle before they look at the duration, and the
	// window mounts and drops rows on every scroll frame. Off means no transition object at all.
	// `ui/perf/scroll.mjs --target=queue --playing --rows=400` (Chromium, 4x), frames over 20 ms:
	// 15/7/11% with the directives taking a zero duration, 0/1/2% with this. The pill and the
	// playing row's bars measured as nothing (ablated: 0/0/2% and 1/1/2%).
	const arrive = (node: Element, ms: number) =>
		ms ? fly(node, { y: -6, duration: ms, easing: cubicOut }) : {};
	const leave = (node: Element, ms: number) => (ms ? fade(node, { duration: ms * 0.8 }) : {});
	let motionSeen = untrack(() => playback.queue);
	$effect.pre(() => {
		const q = playback.queue;
		untrack(() => {
			const prev = motionSeen;
			motionSeen = q;
			const delta = Math.abs(q.items.length - prev.items.length);
			const sameTrack =
				q.items[q.currentIndex]?.video_id === prev.items[prev.currentIndex]?.video_id;
			const reshuffled = q.items !== prev.items && !!q.shuffle !== !!prev.shuffle && sameTrack;
			const still = calm.current;
			motion.rows =
				q.items !== prev.items &&
				!reshuffled &&
				delta <= 25 &&
				prev.items.length > 0 &&
				Math.max(q.items.length, prev.items.length) <= WINDOW_ABOVE &&
				sameTrack &&
				!still
					? 180
					: 0;
			motion.flip = reshuffled || still || q.items.length > WINDOW_ABOVE ? 0 : 200;
			// After the DOM update, and after the follow scroll above has moved the window: the
			// scroll event and its re-render both land before the next frame's callbacks.
			if (reshuffled && !still) requestAnimationFrame(settle);
		});
	});

	/** Shuffle reorders every upcoming row at once: too far for each to slide to its new place, and
	 *  a windowed list doesn't hold most of them to slide. So the rows on screen below the playing
	 *  one settle in instead, top to bottom: at most a screenful, opacity and transform only, once
	 *  per press. Rows above the playing one never moved, so they hold still.
	 *  Chromium 4x, a shuffle then an unshuffle (scratch probe built on `ui/perf/scroll.mjs`):
	 *  400 rows unchanged at 1% of frames over 20 ms; 150 rows 494-513 ms of long tasks with every
	 *  row sliding, 388-462 ms with this. The cost there is re-rendering the reordered rows. */
	function settle() {
		if (!el?.isConnected) return;
		const { top, bottom } = el.getBoundingClientRect();
		let k = 0;
		for (const row of el.querySelectorAll<HTMLElement>('[data-row]')) {
			if (Number(row.dataset.i) <= playback.queue.currentIndex) continue;
			const r = row.getBoundingClientRect();
			if (r.bottom <= top) continue;
			if (r.top >= bottom || k === 12) break;
			row.animate(
				[
					{ opacity: 0, transform: 'translateY(8px)' },
					{ opacity: 1, transform: 'none' }
				],
				{ duration: 240, delay: k++ * 30, easing: 'cubic-bezier(0.2, 0, 0, 1)', fill: 'backwards' }
			);
		}
	}

	onMount(() => {
		toPlaying();
		// Again once the row height is measured and the window has moved onto the playing row.
		let frame = requestAnimationFrame(() => (frame = requestAnimationFrame(() => toPlaying())));
		return () => cancelAnimationFrame(frame);
	});

	// Follow the play pointer. A track change keeps the playing row where it was on screen, as long
	// as it was on screen (`followPlaying`); a different queue altogether opens on its playing row.
	let at = untrack(() => playback.queue.currentIndex);
	let held = untrack(() => playback.queue.items);
	/** The row the user just clicked: it is already under their pointer, so the list stays put. */
	let clicked = -1;
	$effect(() => {
		const { items, currentIndex } = playback.queue;
		untrack(() => {
			const from = at;
			const fromId = held[from]?.video_id;
			at = currentIndex;
			const sameList = items === held;
			held = items;
			const click = clicked === currentIndex;
			clicked = -1;
			if (!el || click) return;
			if (!sameList && items[currentIndex]?.video_id !== fromId) {
				toPlaying();
				requestAnimationFrame(() => toPlaying()); // the window has to move onto it first
				return;
			}
			const to = followPlaying(el.scrollTop, el.clientHeight, sc.rowPx, ROW0, from, currentIndex);
			if (to === null) return;
			const smooth = Math.abs(currentIndex - from) === 1 && !calm.current;
			el.scrollTo({ top: to, behavior: smooth ? 'smooth' : 'instant' });
		});
	});

	function play(i: number) {
		clicked = i;
		expectVideo();
		api.playIndex(i);
	}
</script>

{#snippet rows(list: QueueRow[], w: RowWindow)}
	<!-- The padding stands in for the rows outside the window, so this block is exactly as tall as
	     all of its rows. -->
	<div role="list" style="padding-top:{w.padTop}px;padding-bottom:{w.padBottom}px">
		{#each list.slice(w.start, w.end) as { item, key, i } (key)}
			<!-- data-row: what the scroller measures a row's real height from. `relative!` while
			     windowed (#380): for each row the window drops, flip's `fix()` sets `position:
			     absolute` and forces a layout before the padding grows to stand in for it. At the end
			     of the list that layout is a row short, Chromium clamps scrollTop to it, and the last
			     row can never be reached. The important beats fix()'s inline style, so the row stays
			     in flow until it goes, and a windowed list animates nothing anyway. Chromium, 415
			     rows, wheel to the end: stuck at 22673 of 22729 with the window flipping back 170
			     times, 22729 and none with this. -->
			<div
				data-row
				data-i={i}
				role="listitem"
				class="{windowed ? 'relative!' : 'relative'} {dragFrom === i ? 'opacity-40' : ''}"
				animate:flip={{ duration: motion.flip, easing: cubicOut }}
				in:arrive={motion.rows}
				out:leave={motion.rows}
				draggable={canDrag(i)}
				ondragstart={(e) => onDragStart(e, i)}
				ondragover={(e) => onDragOver(e, i)}
				ondrop={onDrop}
			>
				<!-- Where the drop lands: a bar across the edge of the row it goes in front of. The
				     last row also draws one below itself, nothing else can show a drop at the end. -->
				{#if dropAt === i}
					<div
						class="pointer-events-none absolute inset-x-2 top-0 z-10 h-0.5 rounded-full bg-primary"
					></div>
				{:else if dropAt === i + 1 && i === lastIndex}
					<div
						class="pointer-events-none absolute inset-x-2 bottom-0 z-10 h-0.5 rounded-full bg-primary"
					></div>
				{/if}
				<TrackRow
					song={item}
					index={i}
					active={i === playback.queue.currentIndex}
					hideRating
					onplay={() => play(i)}
					onAdd={() => openAddToPlaylist(item)}
					onRemove={i !== playback.queue.currentIndex && !prefs.queueLocked
						? () => remove(item, i)
						: undefined}
					removeLabel={item.suggested != null
						? t('discover.mix.remove_one')
						: t('player.remove_from_queue')}
					playlistId={playback.queue.sourceId}
					queueIndex={i}
					trailing={item.suggested != null ? mark : undefined}
					note={item.autoplay ? reasonText(reasons[item.video_id]) : undefined}
				/>
				{#snippet mark()}<SuggestionMark song={item} />{/snippet}
			</div>
		{/each}
	</div>
{/snippet}

<!-- A drag cancelled with Esc, or dropped outside the list, never reaches `drop`: without this the
     bar stays painted and the next dragover thinks a drag is still in flight. -->
<svelte:window
	ondragend={() => {
		dragFrom = null;
		dropAt = null;
	}}
/>

<!-- The list on its own, so the side panel, the now-playing view's Queue tab and theater mode
     render the same one instead of drifting apart. -->
{#if view.rows.length}
	<div class="flex shrink-0 items-center gap-3 px-4 pt-3 pb-2">
		<div class="min-w-0 flex-1">
			{#if playback.queue.sourceName}
				<p class="text-xs text-muted-foreground">{t('player.playing_from')}</p>
				<p class="text-sm font-semibold [overflow-wrap:anywhere]">
					{playback.queue.sourceName}
				</p>
			{/if}
			{#if leftLabel}
				<p class="text-xs text-muted-foreground tabular-nums">{leftLabel}</p>
			{/if}
		</div>
		<!-- As in Aura for Android: a locked queue plays on, and its songs stay where they are. -->
		<Button
			variant="ghost"
			size="icon-sm"
			class="shrink-0 cursor-pointer {prefs.queueLocked ? 'text-primary' : 'text-muted-foreground'}"
			aria-pressed={prefs.queueLocked}
			aria-label={t(prefs.queueLocked ? 'player.unlock_queue' : 'player.lock_queue')}
			title={t(prefs.queueLocked ? 'player.unlock_queue' : 'player.lock_queue')}
			onclick={() => setQueueLocked(!prefs.queueLocked).catch((e) => toast.error(String(e)))}
		>
			<HugeiconsIcon
				icon={SquareUnlock02Icon}
				altIcon={SquareLock02Icon}
				showAlt={prefs.queueLocked}
				class="size-4"
			/>
		</Button>
		<!-- Right where its tracks are drawn, rather than three levels into Settings. -->
		<label
			class="flex shrink-0 cursor-pointer items-center gap-2 text-xs font-medium text-muted-foreground"
			title={t('settings.playback.autoplay_hint')}
		>
			{t('player.autoplay')}
			<Switch size="sm" checked={playback.queue.autoplay ?? prefs.autoplay} onCheckedChange={setAutoplay} />
		</label>
	</div>
	{#if playback.queue.prevTrack || (!prefs.queueLocked && (view.queued || suggestions))}
		<div class="flex shrink-0 items-center gap-2 px-2 pb-1">
			<!-- Clicking a song throws the queue away, so the tracks that were actually just played
			     are in the queue we kept. One line for the whole of it: they are not rows of this
			     queue. The backend only sends a title while the restore is still reachable. -->
			{#if playback.queue.prevTrack}
				<Button
					variant="ghost"
					size="xs"
					class="h-auto min-h-7 min-w-0 shrink cursor-pointer gap-1.5 rounded-md px-2 py-1 text-left whitespace-normal text-muted-foreground hover:text-foreground"
					onkeydown={(event) => {
						if (event.key === ' ') event.stopPropagation();
					}}
					onclick={() => api.backToPrevious()}
				>
					<HugeiconsIcon icon={ArrowTurnBackwardIcon} class="size-3.5 shrink-0" />
					<span class="min-w-0 [overflow-wrap:anywhere]">{t('player.back_to', { title: playback.queue.prevTrack })}</span>
				</Button>
			{/if}
			{#if suggestions && !prefs.queueLocked}
				<Button
					variant="ghost"
					size="xs"
					class="ml-auto h-7 min-w-0 shrink cursor-pointer rounded-md px-2 text-muted-foreground hover:text-foreground"
					onkeydown={(event) => {
						if (event.key === ' ') event.stopPropagation();
					}}
					onclick={() => api.removeSuggestions()}
				>
					<span class="truncate">{t('discover.mix.remove_all')}</span>
				</Button>
			{/if}
			{#if view.queued && !prefs.queueLocked}
				<!-- Only what was added by hand: Play next and Add to queue, not the playlist. -->
				<Button
					variant="ghost"
					size="xs"
					class="{suggestions ? '' : 'ml-auto'} h-7 shrink-0 cursor-pointer rounded-md px-2 text-muted-foreground hover:text-foreground"
					onkeydown={(event) => {
						if (event.key === ' ') event.stopPropagation();
					}}
					onclick={() => api.clearQueued()}
				>
					{t('player.clear_queue')}
				</Button>
			{/if}
		</div>
	{/if}
{/if}
<!-- The pill floats over the list, so both sit in one positioned box. `pb-12` is the pill's height
     plus its offset, so at the end of the list it covers no row (#380). dragScroll: reordering
     across a queue taller than the panel needs the edges to pull. -->
<div class="relative flex min-h-0 flex-1 flex-col">
	<div
		class="min-h-0 flex-1 overflow-y-auto px-2 pt-1 pb-12"
		bind:this={el}
		{@attach sc.attach}
		{@attach (node) => dragScroll(node, QUEUE_ROW_MIME)}
	>
		{#if view.rows.length}
			{@render rows(view.rows, wins[0])}
			<!-- Said once, where the list stops, rather than leaving it to look unfinished. -->
			{#if !left.count && !view.autoplay.length && !prefs.autoplay && (playback.queue.repeat ?? 'off') === 'off'}
				<p class="px-2 pt-3 pb-1 text-xs text-muted-foreground" in:fade={{ duration: 150 }}>
					{t('player.queue_ends')}
				</p>
			{/if}
			{#if view.autoplay.length}
				<div
					class="mt-2 flex items-center gap-2 border-t px-2 pt-2.5 pb-1.5 text-muted-foreground"
					in:arrive={motion.rows}
					out:leave={motion.rows}
				>
					<HugeiconsIcon icon={InfinityIcon} class="h-3.5 w-3.5" />
					<span class="text-xs font-medium">{t('player.autoplay')}</span>
				</div>
			{/if}
			{#if playback.queue.autoplay ?? prefs.autoplay}
				<QueueSteering />
			{/if}
			{#if view.autoplay.length}
				{@render rows(view.autoplay, wins[1])}
			{/if}
		{:else}
			<p class="p-4 text-sm text-muted-foreground">{t('player.empty_queue')}</p>
		{/if}
	</div>
	{#if away && appearance.nowPlayingPill}
		<NowPlayingPill above={awayAbove} onclick={() => toPlaying(true)} />
	{/if}
</div>
