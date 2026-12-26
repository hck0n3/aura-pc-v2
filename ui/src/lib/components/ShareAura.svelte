<script lang="ts">
	// "Share Aura": the app itself, for a friend. One link that lists the download for every system
	// (site/index.html, on GitHub Pages), the same one Aura for Android shares. A system's card
	// narrows the link to that system, and choosing it again goes back to all of them.
	import { onMount } from 'svelte';
	import { fade } from 'svelte/transition';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		AndroidIcon,
		AppleIcon,
		Cancel01Icon,
		Copy01Icon,
		Mail01Icon,
		TelegramIcon,
		Tick02Icon,
		Tv02Icon,
		WhatsappIcon,
		WindowsNewIcon
	} from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import LinuxIcon from './LinuxIcon.svelte';
	import LogoMark from './LogoMark.svelte';
	import * as api from '$lib/api';
	import { copyText } from '$lib/clipboard';
	import { toast, ui } from '$lib/player.svelte';
	import { windowCorners } from '$lib/win.svelte';
	import { t } from '$lib/i18n.svelte';

	const PAGE = 'https://hck0n3.github.io/aura-pc-v2/';
	// Two Android files: most phones take the small 64-bit one; TVs and older devices are often 32-bit
	// and take the one with every architecture.
	const SYSTEMS = [
		{ id: 'android', name: 'Android', icon: AndroidIcon },
		{ id: 'tv', name: 'Android TV', icon: Tv02Icon },
		{ id: 'windows', name: 'Windows', icon: WindowsNewIcon },
		{ id: 'mac', name: 'Mac', icon: AppleIcon },
		{ id: 'linux', name: 'Linux', icon: null }
	] as const;

	let only = $state<(typeof SYSTEMS)[number] | null>(null);
	const url = $derived(only ? `${PAGE}#${only.id}` : PAGE);
	const onlyName = $derived(only?.id === 'tv' ? t('share_aura.tv_name') : only?.name);
	const message = $derived(
		onlyName ? t('share_aura.message_one', { system: onlyName }) : t('share_aura.message')
	);

	let qr = $state<[string, number] | null>(null);
	$effect(() => {
		const wanted = url;
		api.linkQr(wanted).then(
			(code) => {
				if (wanted === url) qr = code;
			},
			() => (qr = null)
		);
	});

	const via = $derived([
		{
			label: 'WhatsApp',
			icon: WhatsappIcon,
			href: `https://wa.me/?text=${encodeURIComponent(`${message}\n${url}`)}`
		},
		{
			label: 'Telegram',
			icon: TelegramIcon,
			href: `https://t.me/share/url?url=${encodeURIComponent(url)}&text=${encodeURIComponent(message)}`
		},
		{
			// Gmail on the web: `openExternal` only opens web links.
			label: t('share_aura.email'),
			icon: Mail01Icon,
			href: `https://mail.google.com/mail/?view=cm&fs=1&su=${encodeURIComponent('Aura Hi-Res')}&body=${encodeURIComponent(`${message}\n${url}`)}`
		}
	]);

	let copied = $state(false);
	function copy() {
		copyText(url).then(
			() => {
				copied = true;
				setTimeout(() => (copied = false), 1500);
			},
			() => toast.error(t('toasts.could_not_copy_link'))
		);
	}

	const close = () => (ui.shareAura = false);
	let panel: HTMLElement;
	onMount(() => {
		const before = document.activeElement as HTMLElement | null;
		panel.focus();
		return () => before?.focus();
	});
</script>

<svelte:window
	onkeydown={(e) => {
		if (e.key === 'Escape') close();
	}}
/>

<!-- Under the title bar (z-50), like every dialog's backdrop, so the window can still be moved. -->
<div
	bind:this={panel}
	transition:fade={{ duration: 150 }}
	role="dialog"
	aria-modal="true"
	aria-label={t('share_aura.button')}
	tabindex="-1"
	data-testid="share-aura"
	class="fixed inset-0 z-[49] overflow-hidden bg-background text-foreground outline-none {windowCorners()}"
>
	<div class="glow pointer-events-none absolute inset-0"></div>
	<LogoMark
		colours
		width={3.4}
		class="pointer-events-none absolute -right-32 -top-24 size-[56rem] opacity-40 xl:opacity-70"
	/>

	<div class="absolute inset-0 overflow-y-auto pt-9">
		<Button
			variant="secondary"
			size="icon"
			class="absolute right-6 top-14 z-10 rounded-full"
			aria-label={t('common.close')}
			onclick={close}
		>
			<HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
		</Button>

		<div class="mx-auto flex min-h-full max-w-[92rem] flex-col justify-center gap-10 px-10 py-10 lg:px-16">
			<div class="flex flex-wrap items-center justify-between gap-10">
				<div class="min-w-0 max-w-xl flex-1 basis-96">
					<p class="text-sm font-bold uppercase tracking-[0.14em]">Aura Hi-Res</p>
					<h1
						class="mt-3 whitespace-pre-line font-heading text-6xl font-extrabold leading-[1.02] tracking-tight xl:text-8xl"
					>{t('share_aura.title')}</h1>
					<p class="mt-5 text-lg leading-relaxed text-muted-foreground">{t('share_aura.body')}</p>
					<div class="mt-8 flex flex-wrap items-center gap-3">
						<Button class="h-13 gap-2.5 rounded-full px-7 text-base" onclick={copy}>
							<!-- altIcon/showAlt, not a ternary: `icon` is read once at mount. -->
							<HugeiconsIcon icon={Copy01Icon} altIcon={Tick02Icon} showAlt={copied} class="size-5" />
							{copied ? t('common.done') : t('share_aura.copy')}
						</Button>
						{#each via as v (v.icon)}
							<Button
								variant="secondary"
								class="size-13 rounded-full"
								title={v.label}
								aria-label={v.label}
								onclick={() => api.openExternal(v.href).catch((e) => toast.error(String(e)))}
							>
								<HugeiconsIcon icon={v.icon} class="size-6" />
							</Button>
						{/each}
					</div>
				</div>

				<div class="glass flex w-80 flex-col items-center rounded-[2rem] border p-6 text-center lg:mr-10">
					<h2 class="text-lg font-bold">
						{onlyName ? t('share_aura.for_system', { system: onlyName }) : t('share_aura.everyone')}
					</h2>
					<p class="mt-1 text-sm text-muted-foreground">{t('share_aura.scan')}</p>
					<!-- White in every theme: a dark QR on a dark page does not scan. -->
					<div class="mt-4 size-60 overflow-hidden rounded-3xl bg-white">
						{#if qr}
							<svg
								viewBox="0 0 {qr[1]} {qr[1]}"
								role="img"
								aria-label={url}
								shape-rendering="crispEdges"
								class="size-full text-black"
							>
								<path d={qr[0]} fill="currentColor" />
							</svg>
						{/if}
					</div>
				</div>
			</div>

			<div>
				<h2 class="mb-3 text-sm font-semibold text-muted-foreground">{t('share_aura.only_one')}</h2>
				<!-- Two and three cards on a narrow window, five in a row on a wide one: never a hole. -->
				<div class="grid grid-cols-6 gap-4 lg:grid-cols-5">
					{#each SYSTEMS as s, i (s.id)}
						<button
							type="button"
							aria-pressed={only?.id === s.id}
							onclick={() => (only = only?.id === s.id ? null : s)}
							class="glass {i < 2 ? 'col-span-3' : 'col-span-2'} flex min-h-36 cursor-pointer flex-col gap-7 rounded-3xl border p-5 text-left transition-colors hover:border-primary/60 aria-pressed:border-primary aria-pressed:bg-primary/15 lg:col-span-1"
						>
							{#if s.icon}
								<HugeiconsIcon icon={s.icon} class="size-10" />
							{:else}
								<LinuxIcon class="size-10" />
							{/if}
							<span>
								<span class="block text-lg font-bold">{s.name}</span>
								<span class="mt-0.5 block text-sm text-muted-foreground">{t(`share_aura.${s.id}`)}</span>
							</span>
						</button>
					{/each}
				</div>
			</div>
		</div>
	</div>
</div>

<style>
	.glow {
		background: radial-gradient(60rem 46rem at 80% 16%, rgb(47 125 240 / 0.32), transparent 75%);
	}
	/* Opaque enough without a backdrop blur, which WebKitGTK repaints on every hover. */
	.glass {
		background-color: color-mix(in srgb, var(--card) 88%, transparent);
	}
	.glass[aria-pressed='true'] {
		background-color: color-mix(in srgb, var(--primary) 16%, var(--card));
	}
</style>
