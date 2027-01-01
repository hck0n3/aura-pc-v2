<script lang="ts">
	// How songs are mixed, from the player bar: the DJ transition, or, in the betas, DJ Pro. Never both.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { TurntableIcon } from '@hugeicons/core-free-icons';
	import { Button, buttonVariants } from '$lib/components/ui/button';
	import * as Popover from '$lib/components/ui/popover';
	import { Switch } from '$lib/components/ui/switch';
	import { t } from '$lib/i18n.svelte';
	import { prefs, setDj, toast } from '$lib/player.svelte';

	const MODES = [
		{ mode: 'transition', name: 'settings.playback.dj', about: 'player.dj_about' },
		{ mode: 'pro', name: 'settings.playback.dj_pro', about: 'player.dj_pro_about' }
	] as const;

	const title = $derived(
		prefs.dj === 'off'
			? t(prefs.djPro ? 'player.dj_both_off' : 'player.dj_off')
			: prefs.dj === 'pro'
				? t('player.dj_pro_on')
				: t('player.dj_on')
	);
	const lit = $derived(
		prefs.dj === 'off'
			? ''
			: 'bg-primary/15 text-primary hover:bg-primary/25 hover:text-primary'
	);

	// The song playing keeps its sound, so the press says when the change will be heard.
	async function toggle() {
		const mode = prefs.dj === 'off' ? 'transition' : 'off';
		await setDj(mode);
		if (prefs.dj === mode)
			toast.success(t(mode === 'off' ? 'player.dj_turned_off' : 'player.dj_turned_on'));
	}
</script>

{#if prefs.djPro}
	<Popover.Root>
		<Popover.Trigger
			class="{buttonVariants({ variant: 'ghost', size: 'icon-sm' })} {lit}"
			aria-label={title}
			{title}
		>
			<HugeiconsIcon icon={TurntableIcon} class="h-5 w-5" />
		</Popover.Trigger>
		<Popover.Content side="top" sideOffset={8} class="w-80 gap-0 p-1.5">
			{#each MODES as m (m.mode)}
				<label
					class="flex w-full cursor-pointer items-center gap-3 rounded-lg px-2.5 py-2 hover:bg-foreground/10"
				>
					<span class="min-w-0 flex-1">
						<span class="block text-sm font-semibold">{t(m.name)}</span>
						<span class="block text-xs text-muted-foreground">{t(m.about)}</span>
					</span>
					<Switch
						checked={prefs.dj === m.mode}
						onCheckedChange={(on) => setDj(on ? m.mode : 'off')}
						aria-label={t(m.name)}
					/>
				</label>
			{/each}
			<p class="px-2.5 pt-1.5 pb-1 text-xs text-muted-foreground">{t('player.dj_when')}</p>
		</Popover.Content>
	</Popover.Root>
{:else}
	<Button
		variant="ghost"
		size="icon-sm"
		class={lit}
		onclick={toggle}
		aria-label={t('settings.playback.dj')}
		aria-pressed={prefs.dj !== 'off'}
		{title}
	>
		<HugeiconsIcon icon={TurntableIcon} class="h-5 w-5" />
	</Button>
{/if}
