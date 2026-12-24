<script lang="ts">
	// The license: scan the QR with Aura on the phone, or type the key. It is the whole app while
	// there is no license, and a page over it when opened from Settings.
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

	// `?wanted=true` lands on the checkout itself, as in the Android app.
	const CHECKOUT = 'https://toberto.gumroad.com/l/JR-MUSIC-PRO-OFFICIAL?wanted=true';
	// The Gumroad product's prices, the same ones the Android app shows (LicenseScreens.kt).
	const PRICES = { monthly: 'US$3.74', quarterly: 'US$10', semiannual: 'US$15', yearly: 'US$24' };

	let key = $state('');
	let email = $state('');
	let busy = $state<'activate' | 'check' | 'demo' | null>(null);
	let demoOffline = $state(false);
	let stillUnpaid = $state(false);

	const view = $derived(license.status?.state ?? 'first_run');
	/** Nothing can be activated without a connection, so that state only offers to try again. */
	const offline = $derived(view === 'needs_connection');
	const hint = $derived(license.status?.keyHint ?? null);

	const heading = $derived.by(() => {
		if (view === 'demo' || view === 'active')
			return { title: t('license.activate_title'), body: t('license.activate_body') };
		return { title: t(`license.${view}_title`), body: t(`license.${view}_body`) };
	});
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
		return () => {
			license.link = null;
			api.licenseLinkStop().catch(() => {});
		};
	});

	async function activate(e: Event) {
		e.preventDefault();
		if (busy || (!key.trim() && !hint)) return;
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
</script>

<div class="relative min-h-0 flex-1 overflow-y-auto bg-background" data-testid="license">
	{#if onClose}
		<Button
			variant="ghost"
			size="icon-sm"
			class="absolute right-4 top-4"
			aria-label={t('common.close')}
			onclick={onClose}
		>
			<HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
		</Button>
	{/if}

	<div class="mx-auto flex min-h-full max-w-3xl flex-col justify-center gap-7 px-8 py-8">
		<header class="flex flex-col items-center text-center">
			<LogoMark class="size-11 text-primary" />
			<h1 class="mt-3 font-heading text-2xl font-bold">{heading.title}</h1>
			<p class="mt-1.5 max-w-lg text-balance text-sm leading-relaxed text-muted-foreground">{heading.body}</p>
			{#if offline || view === 'expired'}
				<div class="mt-4 flex flex-wrap justify-center gap-2">
					{#if view === 'expired'}
						<Button onclick={() => api.openExternal(CHECKOUT)}>{t('license.renew')}</Button>
					{/if}
					<Button variant={offline ? 'default' : 'outline'} disabled={!!busy} onclick={check}>
						{busy === 'check'
							? t('license.checking')
							: offline
								? t('common.try_again')
								: t('license.already_paid')}
					</Button>
				</div>
				{#if stillUnpaid}
					<p class="mt-3 text-sm text-muted-foreground" role="status">{t('license.not_paid_yet')}</p>
				{/if}
			{/if}
		</header>

		{#if !offline}
			<div class="grid grid-cols-2 overflow-hidden rounded-xl border bg-card">
				<section class="flex flex-col items-center border-r px-6 py-6 text-center">
					<h2 class="text-sm font-semibold">{t('license.qr_title')}</h2>
					<p class="mt-1 text-xs leading-relaxed text-muted-foreground">{t('license.qr_body')}</p>
					<!-- White in every theme: a dark QR on a dark page does not scan. -->
					<div class="relative mt-4 size-48 overflow-hidden rounded-lg bg-white">
						{#if license.link}
							<svg
								viewBox="0 0 {license.link.qrSide} {license.link.qrSide}"
								role="img"
								aria-label={t('license.qr_title')}
								shape-rendering="crispEdges"
								class="size-full text-black {linkEnded || license.step === 'received'
									? 'opacity-10'
									: ''}"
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
				</section>

				<form class="flex flex-col px-6 py-6" onsubmit={activate}>
					<h2 class="text-center text-sm font-semibold">{t('license.key_title')}</h2>
					<label class="mt-4 text-xs font-medium" for="license-key">{t('license.key_label')}</label>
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
				</form>
			</div>

			<footer class="flex flex-col items-center gap-3 text-center">
				<div class="flex flex-wrap justify-center gap-2">
					{#if view !== 'active' && view !== 'expired'}
						<Button variant="outline" onclick={() => api.openExternal(CHECKOUT)}>
							{t('license.subscribe')}
						</Button>
					{/if}
					{#if view === 'first_run'}
						<Button variant="outline" disabled={!!busy} onclick={demo}>
							{busy === 'demo' ? t('license.checking') : t('license.try_demo')}
						</Button>
					{/if}
				</div>
				{#if demoOffline}
					<p class="text-sm text-destructive" role="status">{t('license.problem_network_error')}</p>
				{/if}
				{#if view !== 'active'}
					<p class="max-w-xl text-xs leading-relaxed text-muted-foreground">
						{t('license.prices', PRICES)}
					</p>
				{/if}
			</footer>
		{/if}
	</div>
</div>
