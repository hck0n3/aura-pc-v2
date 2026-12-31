<!-- «¿La música dejó de sonar?»: runs every repair Aura has and says how it went (rescue.rs). -->
<script lang="ts">
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		AlertCircleIcon,
		CheckmarkCircle02Icon,
		CircleIcon,
		Loading03Icon
	} from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import type { RescueOutcome, RescueStep } from '$lib/api';
	import * as Dialog from '$lib/components/ui/dialog';
	import { Button } from '$lib/components/ui/button';
	import { offline, setOfflineMode } from '$lib/offline.svelte';
	import { auth, toast, ui } from '$lib/player.svelte';
	import { checkForUpdatesInteractive, updateState } from '$lib/updater.svelte';
	import { t } from '$lib/i18n.svelte';

	const STEPS: RescueStep[] = [
		'connection',
		'live_fix',
		'decoder',
		'session',
		'links',
		'test_song'
	];

	let running = $state(false);
	let steps = $state<Partial<Record<RescueStep, api.RescueStepState>>>({});
	let outcome = $state<RescueOutcome | 'update_available' | null>(null);
	let proxy = $state(false);
	/** Seconds left before another run, when the last one was too close. */
	let wait = $state(0);

	onMount(() => {
		const un = api.onRescueStep((s) => (steps[s.step] = s.state));
		return () => un.then((u) => u());
	});

	async function run() {
		running = true;
		steps = {};
		outcome = null;
		wait = 0;
		try {
			const report = await api.rescuePlayback();
			// A newer version may bring what this could not.
			if (report.outcome === 'wait_for_fix') await checkForUpdatesInteractive().catch(() => {});
			proxy = report.proxy;
			outcome =
				report.outcome === 'wait_for_fix' && updateState.available
					? 'update_available'
					: report.outcome;
		} catch (e) {
			if (typeof e === 'number') wait = e;
			else toast.error(String(e));
		} finally {
			running = false;
		}
	}

	function signIn() {
		ui.rescueOpen = false;
		ui.settingsOpen = false;
		api.loginWebview();
	}
</script>

<Dialog.Root bind:open={ui.rescueOpen}>
	<Dialog.Content stacked class="sm:max-w-md">
		<Dialog.Header>
			<Dialog.Title>{t('rescue.title')}</Dialog.Title>
			<Dialog.Description>{t('rescue.intro')}</Dialog.Description>
		</Dialog.Header>

		{#if running || outcome}
			<ul class="flex flex-col gap-2.5">
				{#each STEPS as step (step)}
					{@const state = steps[step]}
					<li class="flex items-center gap-3 text-sm {state ? '' : 'text-muted-foreground'}">
						{#if state === 'running'}
							<HugeiconsIcon icon={Loading03Icon} class="size-5 shrink-0 animate-spin text-primary" />
						{:else if state === 'done'}
							<HugeiconsIcon icon={CheckmarkCircle02Icon} class="size-5 shrink-0 text-primary" />
						{:else if state === 'failed'}
							<HugeiconsIcon icon={AlertCircleIcon} class="size-5 shrink-0 text-destructive" />
						{:else}
							<HugeiconsIcon icon={CircleIcon} class="size-5 shrink-0" />
						{/if}
						<span class="min-w-0 flex-1">{t(`rescue.steps.${step}`)}</span>
					</li>
				{/each}
			</ul>
		{/if}

		<div aria-live="polite">
			{#if outcome}
				<div class="rounded-2xl bg-foreground/5 p-4 ring-1 ring-foreground/10">
					<p class="font-semibold">{t(`rescue.${outcome}.title`)}</p>
					<p class="mt-1 text-sm text-muted-foreground">{t(`rescue.${outcome}.body`)}</p>
					{#if proxy}
						<p class="mt-2 text-sm text-muted-foreground">{t('rescue.proxy')}</p>
					{/if}
				</div>
			{:else if wait}
				<p class="text-sm text-muted-foreground">{t('rescue.wait', { seconds: wait })}</p>
			{/if}
		</div>

		<Dialog.Footer>
			{#if outcome === 'offline_mode_on' && offline.manual}
				<Button
					variant="outline"
					onclick={() => setOfflineMode(false).then(run, (e) => toast.error(String(e)))}
				>
					{t('offline.back')}
				</Button>
			{:else if outcome === 'session_expired' && auth.account?.signedIn}
				<Button variant="outline" onclick={signIn}>{t('common.sign_in_google')}</Button>
			{/if}
			<Button onclick={run} disabled={running}>
				{running ? t('rescue.running') : t('rescue.run')}
			</Button>
		</Dialog.Footer>
	</Dialog.Content>
</Dialog.Root>
