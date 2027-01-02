<script lang="ts">
	// Home's way into "Your year in Aura", in December and the first half of January, once there is
	// enough music for one. Closed, it stays closed for that year.
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Cancel01Icon, PlayIcon } from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import { coverMissed } from '$lib/cover';
	import { seen } from '$lib/hidden.svelte';
	import { t } from '$lib/i18n.svelte';
	import { thumb } from '$lib/thumb';
	import { hasEnough, homeYear, rangeOf } from '$lib/wrapped';

	const DISMISSED = 'wrapped_dismissed';
	const year = homeYear();
	let recap = $state.raw<api.Recap | null>(null);
	const covers = $derived(
		seen(recap?.topSongs.map((s) => s.song) ?? [])
			.flatMap((s) => s.thumbnail ?? []).slice(0, 10) ?? []
	);

	onMount(() => {
		if (year === null || localStorage.getItem(DISMISSED) === String(year)) return;
		api
			.wrapped(...rangeOf({ year }), [0, 0])
			.then((r) => (recap = hasEnough(r) ? r : null))
			.catch(() => {});
	});

	function dismiss() {
		recap = null;
		localStorage.setItem(DISMISSED, String(year));
	}
</script>

{#if recap && year !== null}
	<!-- The warm card of Android's Home: the year, the way in, and the covers that made it. -->
	<section
		class="content-in relative isolate mx-6 mb-6 overflow-hidden rounded-3xl p-6 text-white"
		style="background:linear-gradient(120deg, #8a3b12, #d9480f 45%, #b3125a)"
	>
		{#if covers.length > 2}
			<div class="absolute -top-6 right-16 -z-10 hidden rotate-[-10deg] grid-cols-5 gap-2 xl:grid" aria-hidden="true">
				{#each covers as c, i (i)}
					<img src={thumb(c, 226)} alt="" class="size-24 rounded-xl object-cover" onerror={coverMissed} />
				{/each}
			</div>
		{/if}
		<h2 class="font-heading text-3xl font-black tracking-tight">{t('wrapped.year_button', { year })}</h2>
		<p class="mt-1 font-semibold text-white/90">{t('wrapped.home_line')}</p>
		<a
			href="/wrapped/{year}"
			class="mt-4 inline-flex items-center gap-2 rounded-full bg-white px-5 py-2.5 text-sm font-extrabold text-[#2a0d10] transition-transform hover:scale-[1.03]"
		>
			<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" />
			{t('wrapped.start')}
		</a>
		<button
			class="absolute right-3 top-3 grid size-9 cursor-pointer place-items-center rounded-full bg-black/35 transition-colors hover:bg-black/55"
			aria-label={t('wrapped.home_dismiss')}
			title={t('wrapped.home_dismiss')}
			onclick={dismiss}
		>
			<HugeiconsIcon icon={Cancel01Icon} class="h-4 w-4" />
		</button>
	</section>
{/if}
