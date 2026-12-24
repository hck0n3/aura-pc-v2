<script lang="ts">
	// The player bar while another of the user's devices is in charge: what it plays, its controls,
	// its queue and "Continue here". Same shape as PlayerBar, so the swap doesn't move the page.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		ComputerIcon,
		FavouriteIcon,
		NextIcon,
		PauseIcon,
		PlayIcon,
		PreviousIcon,
		Queue01Icon,
		ShuffleIcon,
		ThumbsDownIcon,
		VolumeHighIcon
	} from '@hugeicons/core-free-icons';
	import { Button, buttonVariants } from '$lib/components/ui/button';
	import * as Popover from '$lib/components/ui/popover';
	import * as api from '$lib/api';
	import type { RemotePlayback, SyncOrder } from '$lib/api';
	import { t } from '$lib/i18n.svelte';
	import { thumb } from '$lib/thumb';
	import LogoMark from './LogoMark.svelte';
	import Marquee from './Marquee.svelte';

	let { remote }: { remote: RemotePlayback } = $props();

	const track = $derived(remote.items[remote.index]);
	const send = (order: SyncOrder) => api.deviceSyncControl(order);

	// The position runs on this computer's clock between reports, so nothing polls. Once a second is
	// what the numbers show, and only while it plays.
	let now = $state(Date.now());
	$effect(() => {
		now = Date.now();
		if (!remote.playing) return;
		const timer = setInterval(() => (now = Date.now()), 1000);
		return () => clearInterval(timer);
	});
	let drag = $state<number | null>(null);
	const position = $derived.by(() => {
		if (drag !== null) return drag;
		const ms = remote.startedAt === null ? (remote.positionMs ?? 0) : now - remote.startedAt;
		return Math.max(0, remote.durationMs > 0 ? Math.min(ms, remote.durationMs) : ms);
	});
	const pct = $derived(remote.durationMs > 0 ? (position / remote.durationMs) * 100 : 0);
	const fmt = (ms: number) => {
		const s = Math.floor(ms / 1000);
		const h = Math.floor(s / 3600);
		const m = Math.floor((s % 3600) / 60);
		return `${h ? `${h}:${String(m).padStart(2, '0')}` : m}:${String(s % 60).padStart(2, '0')}`;
	};

	// One order per step of a drag would flood the other device; the last one counts.
	let volumeDrag = $state<number | null>(null);
	let volumeTimer: ReturnType<typeof setTimeout> | undefined;
	function onVolume(e: Event) {
		volumeDrag = Number((e.target as HTMLInputElement).value);
		clearTimeout(volumeTimer);
		volumeTimer = setTimeout(sendVolume, 200);
	}
	function sendVolume() {
		clearTimeout(volumeTimer);
		if (volumeDrag !== null) send({ kind: 'volume', level: volumeDrag });
		volumeDrag = null;
	}
	const volume = $derived(volumeDrag ?? remote.volume ?? 0);
	let queueOpen = $state(false);
</script>

{#snippet art(url: string, size: string)}
	{#if url}
		<img src={thumb(url, 120)} alt="" class="{size} shrink-0 rounded-lg object-cover" />
	{:else}
		<div
			class="flex {size} shrink-0 items-center justify-center rounded-lg bg-muted text-muted-foreground/20"
		>
			<LogoMark class="size-3/4" />
		</div>
	{/if}
{/snippet}

<footer
	data-player-bar
	data-remote
	data-playing={remote.playing}
	class="flex items-center gap-2 border-t bg-card px-2 py-2.5 sm:gap-4 sm:px-4 sm:py-3"
>
	<div class="flex min-w-0 flex-1 items-center gap-3">
		{@render art(track?.c ?? '', 'h-12 w-12')}
		<div class="min-w-0">
			<Marquee text={track?.t ?? ''} class="text-sm font-medium" />
			<p class="truncate text-xs text-muted-foreground">{track?.a}</p>
			<p class="truncate text-xs font-medium text-primary" role="status">
				{t(remote.playing ? 'player.link_playing_on' : 'player.link_paused_on', {
					name: remote.deviceName
				})}
			</p>
		</div>
		{#if track}
			<div class="flex items-center">
				<Button
					variant="ghost"
					size="icon-sm"
					class="text-muted-foreground"
					onclick={() => send({ kind: 'like', id: track.id })}
					aria-label={t('common.like')}
				>
					<HugeiconsIcon icon={FavouriteIcon} class="h-4 w-4" />
				</Button>
				<Button
					variant="ghost"
					size="icon-sm"
					class="text-muted-foreground"
					onclick={() => send({ kind: 'dislike', id: track.id })}
					aria-label={t('common.dislike')}
				>
					<HugeiconsIcon icon={ThumbsDownIcon} class="h-4 w-4" />
				</Button>
			</div>
		{/if}
	</div>

	<div class="flex flex-[1.5] flex-col items-center gap-1">
		<div class="flex items-center gap-1">
			<Button
				variant="ghost"
				size="icon-sm"
				onclick={() => send({ kind: 'shuffle', on: null })}
				aria-label={t('player.shuffle')}
				aria-pressed={remote.shuffle ?? false}
			>
				<HugeiconsIcon
					icon={ShuffleIcon}
					class="h-4 w-4 {remote.shuffle ? 'text-primary' : 'text-muted-foreground'}"
				/>
			</Button>
			<Button
				variant="ghost"
				size="icon-sm"
				onclick={() => send({ kind: 'prev' })}
				aria-label={t('player.previous')}
			>
				<HugeiconsIcon icon={PreviousIcon} class="h-5 w-5" />
			</Button>
			<Button
				variant="default"
				size="icon"
				data-play-button
				class="rounded-full"
				onclick={() => send({ kind: 'toggle' })}
				aria-label={remote.playing ? t('player.pause') : t('player.play')}
			>
				<!-- `icon` is frozen at mount, so toggle via showAlt (see PlayerBar). -->
				<HugeiconsIcon icon={PauseIcon} altIcon={PlayIcon} showAlt={!remote.playing} class="h-5 w-5" />
			</Button>
			<Button
				variant="ghost"
				size="icon-sm"
				onclick={() => send({ kind: 'next' })}
				aria-label={t('player.next')}
			>
				<HugeiconsIcon icon={NextIcon} class="h-5 w-5" />
			</Button>
			<!-- Balances the shuffle button, so play stays in the middle. -->
			<span class="size-8" aria-hidden="true"></span>
		</div>
		<div class="flex w-full max-w-md items-center gap-2 text-xs text-muted-foreground">
			<span class="min-w-[5ch] text-right tabular-nums">{fmt(position)}</span>
			<input
				type="range"
				class="range w-full flex-1"
				style="--pct:{pct}%"
				min="0"
				max={remote.durationMs}
				value={position}
				disabled={remote.durationMs <= 0}
				oninput={(e) => (drag = Number(e.currentTarget.value))}
				onchange={(e) => {
					send({ kind: 'seek', ms: Math.round(Number(e.currentTarget.value)) });
					drag = null;
				}}
				aria-label={t('player.seek')}
			/>
			<span class="min-w-[5ch] tabular-nums">{fmt(remote.durationMs)}</span>
		</div>
	</div>

	<div class="flex flex-1 items-center justify-end gap-2">
		{#if remote.volume !== null}
			<div class="hidden items-center gap-1.5 text-muted-foreground md:flex">
				<HugeiconsIcon icon={VolumeHighIcon} class="h-4 w-4" />
				<input
					type="range"
					class="range w-24"
					style="--pct:{volume / 10}%"
					min="0"
					max="1000"
					value={volume}
					oninput={onVolume}
					onchange={sendVolume}
					aria-label={t('player.volume')}
				/>
			</div>
		{/if}
		<Popover.Root bind:open={queueOpen}>
			<Popover.Trigger
				class={buttonVariants({ variant: queueOpen ? 'secondary' : 'ghost', size: 'icon-sm' })}
				aria-label={t('devices.queue_of', { device: remote.deviceName })}
			>
				<HugeiconsIcon icon={Queue01Icon} class="h-5 w-5" />
			</Popover.Trigger>
			<Popover.Content side="top" align="end" class="flex max-h-[60vh] w-80 flex-col p-2">
				<p class="truncate px-2 py-1.5 text-sm font-semibold">
					{t('devices.queue_of', { device: remote.deviceName })}
				</p>
				<div class="min-h-0 overflow-y-auto">
					{#each remote.items as item, i (i)}
						<button
							class="flex w-full cursor-pointer items-center gap-2.5 rounded-md px-2 py-1.5 text-left hover:bg-muted {i ===
							remote.index
								? 'bg-muted'
								: ''}"
							aria-current={i === remote.index}
							onclick={() => send({ kind: 'play_item', id: item.id })}
						>
							{@render art(item.c, 'size-9')}
							<span class="min-w-0">
								<span class="block truncate text-sm {i === remote.index ? 'text-primary' : ''}"
									>{item.t}</span
								>
								<span class="block truncate text-xs text-muted-foreground">{item.a}</span>
							</span>
						</button>
					{/each}
				</div>
			</Popover.Content>
		</Popover.Root>
		<Button size="sm" onclick={() => api.deviceSyncTake(remote.deviceId)}>
			<HugeiconsIcon icon={ComputerIcon} class="h-4 w-4" />
			{t('player.link_continue_here')}
		</Button>
	</div>
</footer>
