<script lang="ts">
	// The music video on its own, over the user's other programs: the window made small and kept on
	// top (`float.rs`), with nothing in it but the picture. The buttons come with the pointer and go
	// away after it. A song without a video shows its cover.
	import { onMount } from 'svelte';
	import { fade } from 'svelte/transition';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		Cancel01Icon,
		FullScreenIcon,
		NextIcon,
		PauseIcon,
		PlayIcon,
		PreviousIcon
	} from '@hugeicons/core-free-icons';
	import { getCurrentWindow } from '@tauri-apps/api/window';
	import * as api from '$lib/api';
	import { fitBig } from '$lib/fittitle.svelte';
	import { t } from '$lib/i18n.svelte';
	import { closeFloat } from '$lib/float.svelte';
	import { pageCover, playback, prefs, wheelVolume } from '$lib/player.svelte';
	import { typing } from '$lib/shortcuts';
	import { thumb } from '$lib/thumb';
	import { claimVideo, parkVideo, setHole, showVideo, video, view as windowView } from '$lib/video.svelte';
	import ResizeBorders from './ResizeBorders.svelte';

	const LINGER = 1800;
	let near = $state(true);
	let leaving: ReturnType<typeof setTimeout>;
	function wake() {
		near = true;
		clearTimeout(leaving);
		leaving = setTimeout(() => (near = false), LINGER);
	}
	const shown = $derived(near || playback.paused);
	onMount(() => {
		pageCover.theater = true;
		wake();
		return () => {
			clearTimeout(leaving);
			pageCover.theater = false;
		};
	});

	// mpv draws the picture under the page on Linux and Windows: see `setHole`.
	function holeFor(el: HTMLElement) {
		if (!windowView.visible) return;
		const measure = () => {
			const r = el.getBoundingClientRect();
			setHole({ x: r.left, y: r.top, w: r.width, h: r.height });
		};
		const ro = new ResizeObserver(measure);
		ro.observe(el);
		return () => {
			ro.disconnect();
			setHole(null);
		};
	}

	const pct = $derived(playback.duration ? Math.min(100, (playback.position / playback.duration) * 100) : 0);
	function seek(e: MouseEvent & { currentTarget: HTMLElement }) {
		const r = e.currentTarget.getBoundingClientRect();
		api.seek(((e.clientX - r.left) / r.width) * playback.duration);
	}
	const say = (p: Promise<unknown>) => p.catch(() => {});

	/** Taken by the picture, the window moves; a double click on it brings the app back. */
	function grab(e: MouseEvent) {
		if (e.button !== 0 || (e.target as Element).closest('button')) return;
		if (e.detail === 2) return void closeFloat('player');
		say(getCurrentWindow().startDragging());
	}
	function onKey(e: KeyboardEvent) {
		if (e.key !== 'Escape' || e.defaultPrevented || typing(e.target)) return;
		e.preventDefault();
		closeFloat('player');
	}
	const ROUND = 'flex shrink-0 cursor-pointer items-center justify-center rounded-full hover:bg-white/20';
</script>

<svelte:window onkeydown={onKey} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<section
	class="fixed inset-0 z-40 overflow-hidden text-white select-none {video.hole ? '' : 'bg-black'} {shown
		? ''
		: 'cursor-none'}"
	onpointermove={wake}
	onpointerleave={() => (near = false)}
	onmousedown={grab}
	onwheel={wheelVolume}
>
	{#if prefs.nativeVideo}
		{#if showVideo()}<div class="absolute inset-0" {@attach holeFor}></div>{/if}
	{:else}
		<div
			class="absolute inset-0 [&>video]:!h-full [&>video]:!rounded-none {showVideo() ? '' : 'invisible'}"
			{@attach (box: HTMLElement) => {
				claimVideo(box);
				return () => parkVideo(box);
			}}
		></div>
	{/if}
	{#if !showVideo() && playback.now?.thumbnail}
		<img
			src={thumb(playback.now.thumbnail, 1200)}
			alt=""
			draggable="false"
			class="absolute inset-0 h-full w-full object-contain"
		/>
	{/if}

	{#if shown}
		<div
			transition:fade={{ duration: 150 }}
			class="absolute inset-0 flex flex-col justify-between bg-gradient-to-b from-black/65 via-black/10 to-black/75 p-3"
		>
			<div class="flex items-start gap-2">
				<p class="min-w-0 flex-1 pt-1.5 text-sm font-semibold leading-tight">
					<span class="block [overflow-wrap:anywhere]" {@attach fitBig(playback.now?.title ?? '')}
						>{playback.now?.title}</span
					>
				</p>
				<button
					class="{ROUND} h-8 w-8"
					title={t('player.float_back')}
					aria-label={t('player.float_back')}
					onclick={() => closeFloat('player')}
				>
					<HugeiconsIcon icon={FullScreenIcon} class="h-4 w-4" />
				</button>
				<button
					class="{ROUND} h-8 w-8"
					title={t('player.float_close')}
					aria-label={t('player.float_close')}
					onclick={() => closeFloat('away')}
				>
					<HugeiconsIcon icon={Cancel01Icon} class="h-4 w-4" />
				</button>
			</div>
			<div class="flex flex-col gap-2">
				<div class="flex items-center justify-center gap-4">
					<button class="{ROUND} h-9 w-9" aria-label={t('a11y.previous')} onclick={() => say(api.prevTrack())}>
						<HugeiconsIcon icon={PreviousIcon} class="h-5 w-5" />
					</button>
					<button
						class="flex h-11 w-11 cursor-pointer items-center justify-center rounded-full bg-primary text-primary-foreground hover:opacity-90"
						aria-label={t('a11y.play_pause')}
						onclick={() => say(api.togglePause())}
					>
						<HugeiconsIcon icon={PauseIcon} altIcon={PlayIcon} showAlt={playback.paused} class="h-5 w-5" />
					</button>
					<button class="{ROUND} h-9 w-9" aria-label={t('a11y.next')} onclick={() => say(api.nextTrack())}>
						<HugeiconsIcon icon={NextIcon} class="h-5 w-5" />
					</button>
				</div>
				{#if playback.duration && !playback.now?.live}
					<button class="block w-full cursor-pointer py-1.5" aria-label={t('a11y.seek')} onclick={seek}>
						<span class="block h-1 overflow-hidden rounded-full bg-white/30">
							<span class="block h-full bg-primary" style="width:{pct}%"></span>
						</span>
					</button>
				{/if}
			</div>
		</div>
	{/if}
</section>
<ResizeBorders />
