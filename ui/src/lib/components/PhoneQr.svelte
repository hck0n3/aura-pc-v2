<script lang="ts">
	// The code a phone scans to hand over its license and Google session, with what is happening to
	// it. Whoever shows it starts and stops the code (`$lib/license.svelte`).
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { RefreshIcon } from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import AuraLoader from './AuraLoader.svelte';
	import { license, newLinkCode } from '$lib/license.svelte';
	import { t } from '$lib/i18n.svelte';

	let { label }: { label: string } = $props();

	const linkEnded = $derived(['expired', 'used', 'invalid', 'done'].includes(license.step));
	/** Also what another screen's code brought: activating the license closes the one it was on. */
	const receiving = $derived(license.importing || license.step === 'received');
	const linkStatus = $derived(
		receiving
			? t('license.link_received', { device: license.from })
			: t(`license.link_${license.step}`)
	);
</script>

<!-- White in every theme: a dark QR on a dark page does not scan. -->
<div class="relative mx-auto mt-4 size-44 overflow-hidden rounded-xl bg-white">
	{#if license.link}
		<svg
			viewBox="0 0 {license.link.qrSide} {license.link.qrSide}"
			role="img"
			aria-label={label}
			shape-rendering="crispEdges"
			class="size-full text-black {linkEnded || receiving ? 'opacity-10' : ''}"
		>
			<path d={license.link.qrPath} fill="currentColor" />
		</svg>
	{/if}
	{#if linkEnded && !receiving}
		<div class="absolute inset-0 flex items-center justify-center">
			<Button size="sm" onclick={newLinkCode}>
				<HugeiconsIcon icon={RefreshIcon} strokeWidth={2} />
				{t('license.new_code')}
			</Button>
		</div>
	{:else if !license.link || receiving}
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
