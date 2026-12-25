<script lang="ts">
	// The license: subscribe, scan the QR with Aura on the phone, or type the key. It is the whole app
	// while there is no license, and a page over it when opened from Settings.
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Cancel01Icon, RefreshIcon } from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import { Input } from '$lib/components/ui/input';
	import { Alert, AlertDescription } from '$lib/components/ui/alert';
	import AuraLoader from './AuraLoader.svelte';
	import LogoMark from './LogoMark.svelte';
	import * as api from '$lib/api';
	import { license, newLinkCode, settleActivation } from '$lib/license.svelte';
	import { t } from '$lib/i18n.svelte';

	let { onClose }: { onClose?: () => void } = $props();

	// The Gumroad product and its prices, the same ones the Android app shows (LicenseScreens.kt).
	// `wanted` lands on the checkout itself and `recurrence`, which is the plan's id, on that plan.
	const CHECKOUT = 'https://toberto.gumroad.com/l/JR-MUSIC-PRO-OFFICIAL?wanted=true&recurrence=';
	const PLANS = [
		{ id: 'monthly', price: 'US$3.74', month: null },
		{ id: 'quarterly', price: 'US$10', month: 'US$3.33' },
		{ id: 'biannually', price: 'US$15', month: 'US$2.50' },
		{ id: 'yearly', price: 'US$24', month: 'US$2' }
	] as const;

	let plan = $state<(typeof PLANS)[number]>(PLANS[3]);
	/** The checkout was opened from here, so coming back to the window may be coming back from it. */
	let paying = $state(false);
	/** The key form or the QR, once chosen; until then the state decides. */
	let typing = $state<boolean | null>(null);
	let key = $state('');
	let email = $state('');
	let busy = $state<'activate' | 'check' | 'demo' | null>(null);
	/** The clipboard key already tried, so that coming back again does not try it again. */
	let tried: string | null = null;
	let demoOffline = $state(false);
	let stillUnpaid = $state(false);

	const view = $derived(license.status?.state ?? 'first_run');
	/** Nothing can be activated without a connection, so that state only offers to try again. */
	const offline = $derived(view === 'needs_connection');
	const sells = $derived(!offline && view !== 'active');
	const hint = $derived(license.status?.keyHint ?? null);
	/** A license that needs its email, or an activation that failed, is settled in the form. */
	const form = $derived(!!license.problem || (typing ?? view === 'device_blocked'));

	const heading = $derived(
		view === 'active'
			? { title: t('license.activate_title'), body: t('license.activate_body') }
			: { title: t(`license.${view}_title`), body: t(`license.${view}_body`) }
	);
	const problem = $derived.by(() => {
		if (!license.problem) return null;
		// With the email already there, the license is simply on as many devices as it allows.
		if (license.problem === 'device_mismatch' && email.trim()) return t('license.problem_full');
		return t(`license.problem_${license.problem}`);
	});
	const linkEnded = $derived(['expired', 'used', 'invalid', 'done'].includes(license.step));
	const linkStatus = $derived(
		license.step === 'received'
			? t('license.link_received', { device: license.from })
			: t(`license.link_${license.step}`)
	);

	onMount(() => {
		license.problem = null;
		if (license.status?.state !== 'needs_connection') newLinkCode();
		window.addEventListener('focus', back);
		return () => {
			window.removeEventListener('focus', back);
			license.link = null;
			api.licenseLinkStop().catch(() => {});
		};
	});

	function subscribe() {
		paying = true;
		api.openExternal(CHECKOUT + plan.id);
	}

	/** Back from the checkout: the key copied from the receipt activates on its own, as in Android. A
	 *  renewal brings no new key, so there the one already here is asked about again. */
	async function back() {
		if (!paying || busy) return;
		const copied = await api.licenseCopiedKey().catch(() => null);
		if (busy) return;
		if (copied && copied !== tried) {
			tried = key = copied;
			await activate();
		} else if (view === 'expired') {
			await check();
		}
	}

	async function activate(e?: Event) {
		e?.preventDefault();
		if (busy || (!key.trim() && !hint)) return;
		typing = true;
		busy = 'activate';
		license.problem = null;
		try {
			settleActivation(await api.licenseActivate(key, email));
		} catch {
			license.problem = 'network_error';
		}
		busy = null;
	}

	async function check() {
		busy = 'check';
		stillUnpaid = false;
		try {
			license.status = await api.licenseCheck();
			stillUnpaid = license.status.state === 'expired';
			if (!offline && !license.link) newLinkCode();
		} catch {
			license.problem = 'network_error';
		}
		busy = null;
	}

	async function demo() {
		busy = 'demo';
		demoOffline = false;
		demoOffline = !(await api.licenseStartDemo().catch(() => false));
		busy = null;
	}

	function usePhone() {
		typing = false;
		license.problem = null;
	}
</script>

{#snippet qr()}
	<p class="mt-1 text-xs leading-relaxed text-muted-foreground">{t('license.qr_body')}</p>
	<!-- White in every theme: a dark QR on a dark page does not scan. -->
	<div class="relative mx-auto mt-4 size-44 overflow-hidden rounded-xl bg-white">
		{#if license.link}
			<svg
				viewBox="0 0 {license.link.qrSide} {license.link.qrSide}"
				role="img"
				aria-label={t('license.qr_body')}
				shape-rendering="crispEdges"
				class="size-full text-black {linkEnded || license.step === 'received' ? 'opacity-10' : ''}"
			>
				<path d={license.link.qrPath} fill="currentColor" />
			</svg>
		{/if}
		{#if linkEnded}
			<div class="absolute inset-0 flex items-center justify-center">
				<Button size="sm" onclick={newLinkCode}>
					<HugeiconsIcon icon={RefreshIcon} strokeWidth={2} />
					{t('license.new_code')}
				</Button>
			</div>
		{:else if !license.link || license.step === 'received'}
			<div class="absolute inset-0 flex items-center justify-center"><AuraLoader /></div>
		{/if}
	</div>
	<p class="mt-3 text-xs text-muted-foreground" role="status">{linkStatus}</p>
	{#if license.link && !linkEnded}
		<p class="mt-2 text-xs text-muted-foreground">{t('license.qr_type')}</p>
		<p class="mt-0.5 select-text font-mono text-xs font-semibold" data-testid="license-code">
			{license.link.code}
		</p>
	{/if}
	<Button variant="outline" class="mt-4 w-full" onclick={() => (typing = true)}>
		{t('license.with_key')}
	</Button>
{/snippet}

{#snippet keyForm()}
	<form class="mt-4 flex flex-col text-left" onsubmit={activate}>
		<label class="text-xs font-medium" for="license-key">{t('license.key_label')}</label>
		<Input
			id="license-key"
			class="mt-1.5 font-mono text-xs"
			bind:value={key}
			autocomplete="off"
			spellcheck={false}
			placeholder={hint ? t('license.key_saved', { hint }) : 'XXXXXXXX-XXXXXXXX-XXXXXXXX-XXXXXXXX'}
		/>
		<label class="mt-4 text-xs font-medium" for="license-email">{t('license.email_label')}</label>
		<Input id="license-email" type="email" class="mt-1.5" bind:value={email} autocomplete="email" />
		<p class="mt-1.5 text-xs leading-relaxed text-muted-foreground">{t('license.email_hint')}</p>
		{#if problem}
			<Alert variant="destructive" class="mt-4">
				<AlertDescription>{problem}</AlertDescription>
			</Alert>
		{/if}
		<Button type="submit" class="mt-4 w-full" disabled={!!busy || (!key.trim() && !hint)}>
			{busy === 'activate' ? t('license.checking') : t('license.activate')}
		</Button>
		<Button variant="ghost" class="mt-2 w-full" onclick={usePhone}>{t('license.with_phone')}</Button>
	</form>
{/snippet}

<div class="relative min-h-0 flex-1 overflow-y-auto bg-background" data-testid="license">
	<div aria-hidden="true" class="pointer-events-none absolute inset-0 overflow-hidden">
		<LogoMark
			colours
			width={3}
			class="absolute -right-72 top-4 size-[60rem] opacity-20 dark:opacity-25 md:dark:opacity-55"
		/>
		<div class="fade absolute inset-0"></div>
	</div>
	{#if onClose}
		<Button
			variant="ghost"
			size="icon-sm"
			class="absolute right-4 top-[calc(var(--chrome-top,0px)+0.75rem)] z-10"
			aria-label={t('common.close')}
			onclick={onClose}
		>
			<HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
		</Button>
	{/if}

	<div
		class="relative mx-auto grid min-h-full max-w-7xl content-center items-center gap-x-12 gap-y-6 px-8 pb-8 pt-[calc(var(--chrome-top,0px)+1.5rem)] md:grid-cols-[1fr_20rem] lg:px-14"
	>
		<header class="min-w-0 max-w-xl">
			<p class="text-xs font-bold tracking-[0.2em]">AURA HI-RES</p>
			<h1
				class="mt-3 text-balance font-heading text-5xl font-extrabold leading-none tracking-tight lg:text-6xl"
			>
				{heading.title}
			</h1>
			<p class="mt-4 max-w-md leading-relaxed text-muted-foreground">{heading.body}</p>
			<div class="mt-6 flex flex-wrap gap-3">
				{#if sells}
					<Button class="h-12 px-7 text-base font-bold" onclick={subscribe}>
						{t(view === 'expired' ? 'license.renew' : 'license.subscribe', { price: plan.price })}
					</Button>
				{/if}
				{#if offline || view === 'expired'}
					<Button
						variant={offline ? 'default' : 'outline'}
						class="h-12 px-6 text-base"
						disabled={!!busy}
						onclick={check}
					>
						{busy === 'check'
							? t('license.checking')
							: offline
								? t('common.try_again')
								: t('license.already_paid')}
					</Button>
				{:else if view === 'first_run'}
					<Button
						variant="outline"
						class="h-12 px-6 text-base"
						disabled={!!busy}
						onclick={demo}
					>
						{busy === 'demo' ? t('license.checking') : t('license.try_demo')}
					</Button>
				{/if}
			</div>
			<div role="status" class="max-w-md text-sm leading-relaxed">
				{#if demoOffline}
					<p class="mt-3 text-destructive">{t('license.problem_network_error')}</p>
				{:else if paying && busy === 'activate'}
					<p class="mt-3">{t('license.key_found')}</p>
				{:else if stillUnpaid}
					<p class="mt-3 text-muted-foreground">{t('license.not_paid_yet')}</p>
				{:else if paying}
					<p class="mt-3">{t('license.paying')}</p>
				{/if}
			</div>
		</header>

		{#if !offline}
			<section class="pane rounded-3xl p-5 text-center max-md:order-last">
				<h2 class="font-bold">{t('license.have_title')}</h2>
				{#if form}{@render keyForm()}{:else}{@render qr()}{/if}
			</section>
		{/if}

		{#if sells}
			<div
				role="radiogroup"
				aria-label={t('license.plans')}
				class="grid grid-cols-2 gap-3 md:col-span-2 md:grid-cols-4 lg:gap-4"
			>
				{#each PLANS as p (p.id)}
					<label
						class="pane flex cursor-pointer flex-col rounded-2xl p-4 has-focus-visible:ring-[3px] has-focus-visible:ring-ring/50"
						data-on={plan.id === p.id || undefined}
					>
						<input
							type="radio"
							name="license-plan"
							class="sr-only"
							checked={plan.id === p.id}
							onchange={() => (plan = p)}
						/>
						<span class="flex min-h-5 flex-wrap items-center justify-between gap-1 text-sm font-semibold">
							{t(`license.plan_${p.id}`)}
							{#if p.id === 'yearly'}
								<span
									class="rounded-full bg-primary px-2 py-0.5 text-[11px] font-bold leading-none text-primary-foreground"
								>
									{t('license.best_price')}
								</span>
							{/if}
						</span>
						<span class="mt-1.5 font-heading text-3xl font-extrabold tracking-tight">{p.price}</span>
						<span class="text-xs text-muted-foreground">{t(`license.every_${p.id}`)}</span>
						{#if p.month}
							<span class="mt-1 text-xs font-medium text-primary">
								{t('license.per_month', { price: p.month })}
							</span>
						{/if}
					</label>
				{/each}
			</div>
			<p class="text-xs leading-relaxed text-muted-foreground md:col-span-2">{t('license.terms')}</p>
		{/if}
	</div>
</div>

<style>
	/* The words and the plans stay on the plain background; the rings show in the corner. */
	.fade {
		background:
			linear-gradient(90deg, var(--background) 25%, transparent 80%),
			linear-gradient(0deg, var(--background) 8%, transparent 55%),
			radial-gradient(
				60% 80% at 82% 20%,
				color-mix(in oklab, var(--primary) 22%, transparent),
				transparent 70%
			);
	}
	.pane {
		border: 1px solid var(--border);
		background: color-mix(in oklab, var(--card) 88%, transparent);
	}
	.pane[data-on] {
		border-color: var(--primary);
		background: color-mix(in oklab, var(--primary) 14%, var(--card));
	}
</style>
