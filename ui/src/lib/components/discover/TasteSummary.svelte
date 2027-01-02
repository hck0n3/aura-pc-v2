<script lang="ts">
	// "Your taste" in a few sentences, over the photo of the artist played most. The words are put
	// together here from what the history says (`tastesummary.ts`); nothing is sent anywhere.
	import * as api from '$lib/api';
	import { artistPage } from '$lib/browse';
	import { thumb } from '$lib/thumb';
	import { sentences, shortDecade } from '$lib/tastesummary';
	import { currentLocale, t, type TranslationKey } from '$lib/i18n.svelte';

	let { summary }: { summary: api.TasteSummary } = $props();

	const say = (key: string, params?: Record<string, string | number>) =>
		t(`discover.taste.summary.${key}` as TranslationKey, params);
	const lines = $derived(sentences(summary, say, currentLocale.id));
	const labels = $derived([
		...summary.styles,
		...summary.decades.map((d) => say('decade_chip', { decade: shortDecade(d) }))
	]);

	// The photo only lives on the artist's page; until it is here, the cover of their most heard song.
	const first = $derived(summary.artists[0]);
	let photo = $state<{ id: string; src: string }>();
	$effect(() => {
		const id = first?.id;
		if (!id?.startsWith('UC')) return;
		artistPage(id).then((p) => {
			const src = p?.avatar ?? p?.thumbnail;
			if (src) photo = { id, src };
		});
	});
	let failed = $state<Record<string, boolean>>({});
	const front = $derived(
		[photo?.id === first?.id ? photo?.src : undefined, first?.thumbnail].find((s) => s && !failed[s])
	);
</script>

{#if lines.length}
	<section class="relative mb-10 min-h-80 overflow-hidden rounded-3xl bg-card">
		{#if front}
			<img
				src={thumb(front, 1200)}
				alt=""
				draggable="false"
				class="absolute inset-y-0 right-0 h-full w-3/5 object-cover object-[center_25%]"
				onerror={() => (failed = { ...failed, [front]: true })}
			/>
			<div
				class="absolute inset-0 bg-gradient-to-r from-card from-40% via-card/70 via-65% to-card/10"
			></div>
		{/if}
		<div class="relative flex min-h-80 max-w-2xl flex-col justify-center gap-4 p-8">
			<p class="text-xs font-semibold tracking-[0.14em] text-primary uppercase">{say('title')}</p>
			<h2 class="font-heading text-3xl leading-tight font-bold tracking-tight">{lines[0]}</h2>
			<p class="max-w-xl leading-relaxed text-foreground/80">{lines.slice(1).join(' ')}</p>
			<ul class="flex flex-wrap gap-2">
				{#each labels as label (label)}
					<li class="rounded-full border border-foreground/15 bg-foreground/5 px-3.5 py-1.5 text-sm">
						{label}
					</li>
				{/each}
				{#each summary.artists.slice(0, 2) as a (a.name)}
					<li>
						<a
							href={a.id ? `/artist/${encodeURIComponent(a.id)}` : undefined}
							class="block rounded-full border border-foreground/15 bg-foreground/5 px-3.5 py-1.5 text-sm {a.id
								? 'hover:bg-foreground/10'
								: ''}">{a.name}</a
						>
					</li>
				{/each}
			</ul>
			<p class="text-xs text-muted-foreground">{say('note')}</p>
		</div>
	</section>
{/if}
