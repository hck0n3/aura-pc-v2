<script lang="ts">
	// The lists that fill themselves (`own/rules.rs`), as tiles above the user's own music.
	import { onMount } from 'svelte';
	import { goto } from '$app/navigation';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Add01Icon } from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import { t } from '$lib/i18n.svelte';
	import { ownMusic, songsLine } from '$lib/own.svelte';
	import OwnTile from './OwnTile.svelte';
	import SectionHeading from './SectionHeading.svelte';

	let {
		sources,
		making = true
	}: {
		sources: api.OwnSource[];
		/** With the way to make a new one; without it, nothing is shown until there is one. */
		making?: boolean;
	} = $props();

	let lists = $state.raw<api.AutoCard[]>([]);
	let turn = 0;
	async function load() {
		const mine = ++turn;
		const all = await Promise.all(sources.map((s) => api.ownAutoLists(s).catch(() => [])));
		if (mine === turn) lists = all.flat();
	}
	// What is in them changes with the collection.
	const stale = $derived(sources.map((s) => ownMusic[s].stale).join());
	$effect(() => {
		void stale;
		load();
	});
	onMount(() => {
		const off = api.onOwnAutoLists(load);
		return () => void off.then((stop) => stop());
	});

	const COLORS = ['#6A5BFF, #1C7F8F', '#FF5C8A, #6B2A9E', '#1FC9B0, #0B4E7E', '#FFB547, #A8321A', '#2FA6F0, #3A2A9E'];
	const colorOf = (id: string) => COLORS[parseInt(id.slice(-4), 16) % COLORS.length] ?? COLORS[0];
	const make = () => goto(`/auto?source=${sources[0]}`);
</script>

{#if making || lists.length}
	<section class="mb-8">
		<SectionHeading title={t('own.auto.title')} />
		<div class="grid grid-cols-2 gap-3 md:grid-cols-3 min-[70rem]:grid-cols-6">
			{#each lists as list (list.id)}
				<OwnTile
					title={list.title}
					line={songsLine(list.songs)}
					faces={list.faces}
					colors={colorOf(list.id)}
					onclick={() => goto(`/auto?id=${list.id}`)}
				/>
			{/each}
			{#if making}
				<button
					class="flex h-[7.25rem] cursor-pointer flex-col items-start justify-between rounded-3xl border border-dashed px-4 py-3.5 text-left hover:border-primary hover:text-primary"
					onclick={make}
				>
					<HugeiconsIcon icon={Add01Icon} class="h-5 w-5" />
					<span>
						<span class="block text-sm font-bold leading-tight">{t('own.auto.new')}</span>
						<span class="mt-0.5 block text-xs text-muted-foreground">{t('own.auto.new_line')}</span>
					</span>
				</button>
			{/if}
		</div>
	</section>
{/if}
