<script lang="ts">
	// The sleep timer: a moon in the player bar, with the time left beside it while it runs. The
	// timer itself lives in Rust (sleep.rs), so closing this window to the tray does not stop it.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Moon02Icon, Tick02Icon } from '@hugeicons/core-free-icons';
	import { buttonVariants } from '$lib/components/ui/button';
	import * as Popover from '$lib/components/ui/popover';
	import * as api from '$lib/api';
	import { countdown } from '$lib/countdown';
	import { t } from '$lib/i18n.svelte';
	import { playback, toast } from '$lib/player.svelte';
	import { followSleepTimer, sleep } from '$lib/sleep.svelte';

	const PRESETS = [15, 30, 45, 60];
	const EXTEND = 15;
	const ROW =
		'flex w-full cursor-pointer items-center rounded-lg px-2.5 py-1.5 text-left text-sm tabular-nums hover:bg-foreground/10 disabled:pointer-events-none disabled:opacity-40';

	followSleepTimer();

	let open = $state(false);
	let now = $state(Date.now());

	const timer = $derived(sleep.timer);
	const left = $derived(timer.mode === 'time' ? countdown(timer.endsAt - now) : '');
	const status = $derived(
		timer.mode === 'time'
			? t('player.sleep.stops_in', { time: left })
			: timer.mode === 'song'
				? t('player.sleep.stops_after_song')
				: ''
	);

	// One tick a second, and only while there is a countdown somebody can see.
	$effect(() => {
		if (timer.mode !== 'time') return;
		const tick = () => {
			if (!document.hidden) now = Date.now();
		};
		tick();
		const id = setInterval(tick, 1000);
		document.addEventListener('visibilitychange', tick);
		return () => {
			clearInterval(id);
			document.removeEventListener('visibilitychange', tick);
		};
	});

	function set(args: api.SleepRequest) {
		open = false;
		api.setSleepTimer(args)
			.then((s) => (sleep.timer = s))
			.catch((e) => toast.error(String(e)));
	}
</script>

<Popover.Root bind:open>
	<Popover.Trigger
		class="{buttonVariants({
			variant: open ? 'secondary' : 'ghost',
			size: 'icon-sm'
		})} {timer.mode === 'time' ? 'w-auto gap-1 px-1.5' : ''}"
		aria-label={status ? `${t('player.sleep.title')}. ${status}` : t('player.sleep.title')}
		title={status || t('player.sleep.title')}
	>
		<HugeiconsIcon
			icon={Moon02Icon}
			class="h-5 w-5 {timer.mode === 'off' ? '' : 'text-primary'}"
		/>
		{#if left}
			<span class="text-xs font-medium text-primary tabular-nums" aria-hidden="true">{left}</span>
		{/if}
	</Popover.Trigger>
	<Popover.Content side="top" sideOffset={8} class="w-56 gap-0 p-1.5">
		<div class="px-2.5 pt-1 pb-1.5">
			<p class="text-xs font-medium text-muted-foreground">{t('player.sleep.title')}</p>
			{#if status}
				<p class="mt-0.5 text-sm font-semibold text-primary tabular-nums">{status}</p>
			{/if}
		</div>
		{#each PRESETS as minutes (minutes)}
			<button type="button" class={ROW} onclick={() => set({ minutes })}>
				{t('player.sleep.minutes', { minutes })}
			</button>
		{/each}
		<button
			type="button"
			class="{ROW} {timer.mode === 'song' ? 'font-semibold text-primary' : ''}"
			disabled={!playback.now}
			onclick={() => set({ afterSong: true })}
		>
			{t('player.sleep.end_of_song')}
			{#if timer.mode === 'song'}
				<HugeiconsIcon icon={Tick02Icon} class="ml-auto h-4 w-4" />
			{/if}
		</button>
		{#if timer.mode !== 'off'}
			<div class="mx-2.5 my-1 h-px bg-border"></div>
			{#if timer.mode === 'time'}
				<button type="button" class={ROW} onclick={() => set({ minutes: EXTEND, extend: true })}>
					{t('player.sleep.extend', { minutes: EXTEND })}
				</button>
			{/if}
			<button type="button" class={ROW} onclick={() => set({})}>
				{t('player.sleep.turn_off')}
			</button>
		{/if}
	</Popover.Content>
</Popover.Root>
