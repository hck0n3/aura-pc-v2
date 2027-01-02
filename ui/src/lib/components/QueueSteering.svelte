<script lang="ts">
	// What the smart queue follows, over the songs it adds: the style and the moment, both to be
	// corrected, what it favours, and the radios it can be turned to. As in Aura for Android.
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { ArrowDown01Icon, Tick02Icon } from '@hugeicons/core-free-icons';
	import * as Popover from '$lib/components/ui/popover';
	import * as api from '$lib/api';
	import { playback, toast } from '$lib/player.svelte';
	import { chipsWith, followed, sameChip, styleNames } from '$lib/steering';
	import { t } from '$lib/i18n.svelte';

	const MOMENTS: api.QueueMoment[] = ['exercise', 'focus', 'party', 'relax'];
	const FOCUS = [
		{ value: 'FAMILIAR', label: 'hidden.focus.familiar' },
		{ value: 'BALANCED', label: 'hidden.focus.balanced' },
		{ value: 'DISCOVER', label: 'hidden.focus.discover' }
	] as const;

	let steering = $state.raw<api.QueueSteering | null>(null);
	let offered = $state.raw<api.QueueChip[]>([]);
	let styleOpen = $state(false);
	let momentOpen = $state(false);
	/** The radio being fetched, lit while it comes. */
	let turning = $state.raw<api.QueueChip | null>(null);

	let asked = 0;
	function refresh() {
		const mine = ++asked;
		api.queueSteering()
			.then((s) => mine === asked && (steering = s))
			.catch(() => {});
	}

	const playing = $derived(playback.now?.videoId);
	$effect(() => {
		void playback.queue.items;
		void playing;
		refresh();
	});
	$effect(() => {
		const id = playing;
		if (!id) return;
		let stale = false;
		api.queueChips()
			.then((c) => !stale && (offered = c))
			.catch(() => {});
		return () => (stale = true);
	});
	onMount(() => {
		const off = api.onQueueSteering(refresh);
		return () => void off.then((stop) => stop());
	});

	const on = $derived(turning ?? steering?.chip);
	const chips = $derived(chipsWith(offered, steering?.chip));

	const failed = (e: unknown) => toast.error(String(e));
	function style(said: api.StyleSaid | null) {
		styleOpen = false;
		api.setQueueStyle(said).catch(failed);
	}
	function faith(christian: boolean, rebuild: boolean) {
		styleOpen = false;
		api.setQueueFaith(christian, rebuild).catch(failed);
	}
	function moment(m: api.QueueMoment | null) {
		momentOpen = false;
		api.setQueueMoment(m).catch(failed);
	}
	function focus(f: api.QueueFocus) {
		if (steering) steering = { ...steering, focus: f };
		api.setSetting('queue_focus', f).catch(failed);
	}
	async function turn(chip: api.QueueChip) {
		if (turning || (on && sameChip(on, chip))) return;
		turning = chip;
		try {
			if (!(await api.turnQueue(chip))) toast(t('hidden.steer.nothing_new'));
		} catch (e) {
			failed(e);
		}
		turning = null;
		refresh();
	}

	const chipClass = (active: boolean) =>
		`max-w-full cursor-pointer truncate rounded-full px-3 py-1 text-xs font-medium transition-colors ${
			active
				? 'bg-primary text-primary-foreground'
				: 'bg-foreground/5 text-foreground/75 hover:bg-foreground/10 hover:text-foreground'
		}`;
	const triggerClass =
		'flex max-w-full cursor-pointer items-center gap-1.5 rounded-full bg-foreground/5 px-3 py-1 text-xs font-medium transition-colors hover:bg-foreground/10 data-[state=open]:bg-foreground/10';
</script>

{#snippet option(label: string, selected: boolean, onclick: () => void)}
	<button
		type="button"
		class="flex w-full cursor-pointer items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-sm hover:bg-foreground/10 {selected
			? 'font-semibold text-primary'
			: ''}"
		{onclick}
	>
		<span class="min-w-0 flex-1">{label}</span>
		{#if selected}
			<HugeiconsIcon icon={Tick02Icon} class="h-4 w-4 shrink-0" />
		{/if}
	</button>
{/snippet}

{#if steering}
	{@const { follow, styles } = steering}
	<div class="flex flex-col gap-2 px-2 pt-1 pb-2.5">
		{#if follow || steering.moment}
			<div class="flex flex-wrap gap-2">
				{#if follow}
					{@const exact = follow.override?.kind === 'exact' ? follow.override.style : null}
					{@const detected = styleNames(follow.detected, styles)}
					<Popover.Root bind:open={styleOpen}>
						<Popover.Trigger class={triggerClass} title={t('hidden.steer.style_hint')}>
							<span class="truncate">
								{t('hidden.steer.following', { style: followed(follow, styles, t) })}
							</span>
							<HugeiconsIcon icon={ArrowDown01Icon} class="h-3.5 w-3.5 shrink-0 opacity-60" />
						</Popover.Trigger>
						<Popover.Content
							align="start"
							sideOffset={6}
							class="max-h-[min(26rem,var(--bits-popover-content-available-height))] w-64 gap-0 overflow-y-auto p-1.5"
						>
							{@render option(
								detected
									? `${t('hidden.steer.detected')}: ${detected}`
									: t('hidden.steer.detected'),
								!follow.override,
								() => style(null)
							)}
							{@render option(
								t('hidden.steer.similar'),
								follow.override?.kind === 'similar',
								() => style({ kind: 'similar' })
							)}
							{@render option(
								t('hidden.steer.any'),
								follow.override?.kind === 'any_style',
								() => style({ kind: 'any_style' })
							)}
							{@render option(
								t(follow.christian ? 'hidden.steer.not_christian' : 'hidden.steer.is_christian'),
								false,
								() => faith(!follow.christian, false)
							)}
							{@render option(t('hidden.steer.rebuild_christian'), false, () => faith(true, true))}
							{@render option(t('hidden.steer.rebuild_secular'), false, () => faith(false, true))}
							<p class="mt-1.5 border-t px-2.5 pt-2.5 pb-1 text-xs font-medium text-muted-foreground">
								{t('hidden.steer.change_to')}
							</p>
							{#each styles as s (s.id)}
								{@render option(s.name, exact === s.id, () =>
									style({ kind: 'exact', style: s.id })
								)}
							{/each}
						</Popover.Content>
					</Popover.Root>
				{/if}
				{#if steering.moment}
					<Popover.Root bind:open={momentOpen}>
						<Popover.Trigger class={triggerClass} title={t('hidden.steer.moment_hint')}>
							<span class="truncate">
								{t('hidden.steer.moment', {
									moment: t(`hidden.steer.moments.${steering.moment}`)
								})}
							</span>
							<HugeiconsIcon icon={ArrowDown01Icon} class="h-3.5 w-3.5 shrink-0 opacity-60" />
						</Popover.Trigger>
						<Popover.Content align="start" sideOffset={6} class="w-44 gap-0 p-1.5">
							{#each MOMENTS as m (m)}
								{@render option(t(`hidden.steer.moments.${m}`), steering.moment === m, () =>
									moment(m)
								)}
							{/each}
							<div class="my-1 border-t"></div>
							{@render option(t('hidden.steer.moment_remove'), false, () => moment(null))}
						</Popover.Content>
					</Popover.Root>
				{/if}
			</div>
		{/if}
		<div class="flex flex-wrap gap-1.5" role="group" aria-label={t('hidden.focus.title')}>
			{#each FOCUS as f (f.value)}
				<button
					type="button"
					class={chipClass(steering.focus === f.value)}
					aria-pressed={steering.focus === f.value}
					onclick={() => focus(f.value)}
				>
					{t(f.label)}
				</button>
			{/each}
		</div>
		{#if chips.length}
			<div class="flex flex-wrap gap-1.5" aria-busy={!!turning}>
				{#each chips as chip (`${chip.kind}:${chip.radio}`)}
					<button
						type="button"
						class={chipClass(!!on && sameChip(on, chip))}
						aria-pressed={!!on && sameChip(on, chip)}
						onclick={() => turn(chip)}
					>
						{chip.kind === 'related' ? t('hidden.steer.related') : chip.label}
					</button>
				{/each}
			</div>
		{/if}
	</div>
{/if}
