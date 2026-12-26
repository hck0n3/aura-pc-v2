<script lang="ts">
	// Aura needs a Google account: this is the whole app until there is one, right after the license.
	// Signing in here opens Google's own window; the phone's QR brings the account it already has.
	import { onMount, untrack } from 'svelte';
	import { Button } from '$lib/components/ui/button';
	import PhoneQr from './PhoneQr.svelte';
	import RingsBackdrop from './RingsBackdrop.svelte';
	import * as api from '$lib/api';
	import { license, newLinkCode } from '$lib/license.svelte';
	import { auth, toast } from '$lib/player.svelte';
	import { friendlyNetError } from '$lib/neterr';
	import { thumb } from '$lib/thumb';
	import { t } from '$lib/i18n.svelte';

	/** The other accounts saved here, one click away. The one signed out of is not among them. */
	let accounts = $state<api.SavedAccount[]>([]);
	let busy = $state(false);
	let opened = $state(false);
	/** A saved account that did not open: Google's window may still hold it, so it is offered as it is. */
	let expired = $state(false);

	// Not while a phone's answer is being applied: this screen can open in the middle of that, when
	// the license it brought closes the license screen.
	$effect(() => {
		if (!license.importing) untrack(() => license.link || newLinkCode());
	});

	onMount(() => {
		api.getGoogleAccounts().then(
			(a) => (accounts = a),
			() => {}
		);
		return () => {
			license.link = null;
			license.phoneWithoutAccount = false;
			auth.signedOut = false;
			api.licenseLinkStop().catch(() => {});
		};
	});

	/** `another` starts from Google's empty form instead of the account its window last held. */
	async function signIn(another: boolean) {
		try {
			await api.loginWebview(another);
			opened = true;
		} catch (e) {
			toast.error(String(e));
		}
	}

	async function comeBack(account: api.SavedAccount) {
		if (busy) return;
		busy = true;
		try {
			await api.switchGoogleAccount(account.id);
		} catch (e) {
			toast.error(friendlyNetError(String(e), t('errors.unreachable')));
			expired = true;
		}
		busy = false;
	}
</script>

<div class="relative min-h-0 flex-1 overflow-y-auto bg-background" data-testid="sign-in">
	<RingsBackdrop />
	<div
		class="relative mx-auto grid min-h-full max-w-7xl content-center items-center gap-x-12 gap-y-6 px-8 pb-8 pt-[calc(var(--chrome-top,0px)+1.5rem)] md:grid-cols-[1fr_20rem] lg:px-14"
	>
		<header class="min-w-0 max-w-2xl">
			<p class="text-xs font-bold tracking-[0.2em]">AURA HI-RES</p>
			<h1
				class="mt-3 text-balance font-heading text-5xl font-extrabold leading-none tracking-tight lg:text-6xl"
			>
				{t('signin.title')}
			</h1>
			<p class="mt-4 max-w-md leading-relaxed text-muted-foreground">{t('signin.body')}</p>
			<div class="mt-6 flex flex-wrap gap-3">
				{#each accounts as account (account.id)}
					<Button
						class="h-12 max-w-full gap-3 px-6 text-base font-bold"
						disabled={busy}
						onclick={() => comeBack(account)}
					>
						{#if account.thumbnail}
							<img
								src={thumb(account.thumbnail, 64)}
								alt=""
								class="size-7 shrink-0 rounded-full object-cover"
							/>
						{/if}
						<span class="truncate">
							{t('signin.continue_as', { name: account.name ?? account.email ?? t('nav.account') })}
						</span>
					</Button>
				{/each}
				{#if accounts.length}
					<Button variant="outline" class="h-12 px-6 text-base" onclick={() => signIn(true)}>
						{t('signin.other')}
					</Button>
				{/if}
				{#if !accounts.length || expired}
					<Button class="h-12 px-7 text-base font-bold" onclick={() => signIn(false)}>
						{t('common.sign_in_google')}
					</Button>
				{/if}
			</div>
			<p role="status" class="mt-3 min-h-5 max-w-md text-sm leading-relaxed">
				{#if license.phoneWithoutAccount}
					{t('signin.phone_without')}
				{:else if opened}
					{t('signin.window_hint')}
				{:else if auth.signedOut}
					{t('signin.signed_out')}
				{/if}
			</p>
		</header>

		<section class="rounded-3xl border bg-card/88 p-5 text-center">
			<h2 class="font-bold">{t('signin.phone_title')}</h2>
			<p class="mt-1 text-xs leading-relaxed text-muted-foreground">{t('signin.phone_body')}</p>
			<PhoneQr label={t('signin.phone_body')} />
		</section>
	</div>
</div>
