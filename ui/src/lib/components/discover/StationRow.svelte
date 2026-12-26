<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { FavouriteIcon, RadioIcon } from '@hugeicons/core-free-icons';
	import type { Station } from '$lib/api';
	import { playback } from '$lib/player.svelte';
	import { t } from '$lib/i18n.svelte';

	let {
		station,
		country,
		favorite,
		onplay,
		onfavorite
	}: {
		station: Station;
		/** Its country's name in the app's language. */
		country: string;
		favorite: boolean;
		onplay: () => void;
		onfavorite: () => void;
	} = $props();

	const active = $derived(playback.now?.videoId === `RADIO:${station.id}`);
	const about = $derived(
		[
			country,
			station.tags.slice(0, 2).join(', '),
			station.bitrate ? `${station.codec} ${station.bitrate} kbps`.trim() : station.codec
		]
			.filter(Boolean)
			.join(' · ')
	);
	const label = $derived(
		favorite ? t('discover.radio.remove_favorite') : t('discover.radio.add_favorite')
	);
	let noIcon = $state(false); // stations' own servers: many of their icons are gone
</script>

<div
	class="flex items-center gap-1 rounded-xl pr-1 transition hover:bg-accent/10 {active
		? 'bg-primary/10'
		: ''}"
>
	<button
		class="flex min-w-0 flex-1 cursor-pointer items-center gap-3 rounded-xl p-2 text-left"
		onclick={onplay}
	>
		<span
			class="flex h-11 w-11 shrink-0 items-center justify-center overflow-hidden rounded-lg bg-muted text-muted-foreground"
		>
			{#if station.icon && !noIcon}
				<img
					src={station.icon}
					alt=""
					loading="lazy"
					referrerpolicy="no-referrer"
					class="h-full w-full object-contain"
					onerror={() => (noIcon = true)}
				/>
			{:else}
				<HugeiconsIcon icon={RadioIcon} class="h-5 w-5" />
			{/if}
		</span>
		<span class="min-w-0 flex-1">
			<span
				class="block text-sm font-medium [overflow-wrap:anywhere] {active ? 'text-primary' : ''}"
				{@attach fitName(station.name)}
			>
				{station.name}
			</span>
			<span class="block truncate text-xs text-muted-foreground">{about}</span>
		</span>
	</button>
	<button
		class="flex h-9 w-9 shrink-0 cursor-pointer items-center justify-center rounded-full transition hover:bg-muted {favorite
			? 'text-primary'
			: 'text-muted-foreground'}"
		aria-pressed={favorite}
		aria-label={label}
		title={label}
		onclick={onfavorite}
	>
		<HugeiconsIcon icon={FavouriteIcon} class="h-4 w-4 {favorite ? 'fill-current' : ''}" />
	</button>
</div>
