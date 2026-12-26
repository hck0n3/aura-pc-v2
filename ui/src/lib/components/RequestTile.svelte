<script lang="ts">
	// The way into "Ask for music" from Home.
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Loading03Icon, SparklesIcon } from '@hugeicons/core-free-icons';
	import { connectRequest, request } from '$lib/request.svelte';
	import { t } from '$lib/i18n.svelte';

	onMount(connectRequest);
	const working = $derived(request.now.phase.kind === 'working');
</script>

<a
	href="/request"
	class="flex w-full max-w-md items-center gap-3 rounded-2xl bg-primary px-4 py-3 text-primary-foreground transition-[filter] hover:brightness-110"
>
	<HugeiconsIcon
		icon={working ? Loading03Icon : SparklesIcon}
		class="h-5 w-5 shrink-0 {working ? 'animate-spin' : ''}"
	/>
	<span class="min-w-0">
		<span class="block text-sm font-bold [overflow-wrap:anywhere]">{t('request.label')}</span>
		<span class="block truncate text-xs opacity-85">{t('request.card_subtitle')}</span>
	</span>
</a>
