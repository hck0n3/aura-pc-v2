<script lang="ts">
	// Home's way into "Your year in Aura", in December and the first half of January, once there is
	// enough music for one. Closed, it stays closed for that year.
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Cancel01Icon, SparklesIcon } from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import * as api from '$lib/api';
	import { t } from '$lib/i18n.svelte';
	import { hasEnough, homeYear, rangeOf } from '$lib/wrapped';

	const DISMISSED = 'wrapped_dismissed';
	const year = homeYear();
	let show = $state(false);

	onMount(() => {
		if (year === null || localStorage.getItem(DISMISSED) === String(year)) return;
		api
			.wrapped(...rangeOf({ year }), [0, 0])
			.then((r) => (show = hasEnough(r)))
			.catch(() => {});
	});

	function dismiss() {
		show = false;
		localStorage.setItem(DISMISSED, String(year));
	}
</script>

{#if show && year !== null}
	<section
		class="content-in relative mx-6 mb-4 flex items-center gap-4 overflow-hidden rounded-2xl border bg-card/60 p-5"
	>
		<div
			class="pointer-events-none absolute inset-0 -z-10 opacity-20"
			style="background:linear-gradient(100deg, var(--primary), transparent 60%)"
		></div>
		<HugeiconsIcon icon={SparklesIcon} class="h-7 w-7 shrink-0 text-primary" />
		<div class="min-w-0 flex-1">
			<h2 class="font-heading text-lg font-bold">{t('wrapped.home_title', { year })}</h2>
			<p class="text-sm text-muted-foreground">{t('wrapped.home_line')}</p>
		</div>
		<Button href="/wrapped/{year}">{t('wrapped.home_open')}</Button>
		<Button variant="ghost" size="icon-sm" aria-label={t('wrapped.home_dismiss')} onclick={dismiss}>
			<HugeiconsIcon icon={Cancel01Icon} class="h-4 w-4" />
		</Button>
	</section>
{/if}
