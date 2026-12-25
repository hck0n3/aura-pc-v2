<script lang="ts">
	// The quality the music video is playing in, and the menu to change it, as in Aura for Android
	// (AuraVideoQuality.kt). The choice is kept for every video.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Tick02Icon } from '@hugeicons/core-free-icons';
	import * as Popover from '$lib/components/ui/popover';
	import * as api from '$lib/api';
	import { t } from '$lib/i18n.svelte';
	import { playback, toast } from '$lib/player.svelte';
	import { pickQuality, videoHeight } from '$lib/video.svelte';
	import { qualityName } from '$lib/videoquality';

	let {
		class: klass = '',
		side = 'bottom',
		open = $bindable(false)
	}: { class?: string; side?: 'top' | 'bottom'; open?: boolean } = $props();

	const height = $derived(videoHeight());
	let offer: api.VideoQualities | null = $state(null);

	// Asked for on every opening: what is on offer goes with the video.
	$effect(() => {
		const id = playback.now?.videoId;
		if (!open || !id) return;
		let stale = false;
		api.videoQualities(id)
			.then((o) => !stale && (offer = o))
			.catch(() => {});
		return () => (stale = true);
	});
	// The quality picked before stays listed when this video does not come in it.
	const rows = $derived.by(() => {
		if (!offer) return [];
		const { chosen, heights } = offer;
		const all = chosen && !heights.includes(chosen) ? [...heights, chosen] : heights;
		return [0, ...all.toSorted((a, b) => b - a)];
	});

	function pick(h: number) {
		open = false;
		if (h !== offer?.chosen) pickQuality(h).catch((e) => toast.error(String(e)));
	}
</script>

{#if height}
	<Popover.Root bind:open>
		<Popover.Trigger
			class="cursor-pointer text-sm font-semibold tabular-nums transition-colors {klass}"
			aria-label="{t('player.video_quality.title')}: {qualityName(height)}"
			title={t('player.video_quality.title')}
			data-np-keep
		>
			{qualityName(height)}
		</Popover.Trigger>
		<Popover.Content {side} align="end" sideOffset={8} class="w-60 gap-0 p-1.5" data-np-keep>
			<p class="px-2.5 pt-1 pb-1.5 text-xs font-medium text-muted-foreground">
				{t('player.video_quality.title')}
			</p>
			{#if offer?.fixed}
				<p class="px-2.5 pb-1.5 text-sm">{t('player.video_quality.fixed')}</p>
			{:else}
				{#each rows as h (h)}
					<button
						type="button"
						class="flex w-full cursor-pointer items-center gap-3 rounded-lg px-2.5 py-1.5 text-left text-sm hover:bg-foreground/10 {h ===
						offer?.chosen
							? 'font-semibold text-primary'
							: ''}"
						aria-pressed={h === offer?.chosen}
						onclick={() => pick(h)}
					>
						{h ? qualityName(h) : t('player.video_quality.auto')}
						<span class="ml-auto text-xs font-normal text-muted-foreground tabular-nums">
							{h ? `${h}p` : qualityName(height)}
						</span>
						<HugeiconsIcon
							icon={Tick02Icon}
							class="h-4 w-4 shrink-0 {h === offer?.chosen ? '' : 'invisible'}"
						/>
					</button>
				{/each}
			{/if}
		</Popover.Content>
	</Popover.Root>
{/if}
