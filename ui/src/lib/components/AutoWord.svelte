<script lang="ts">
	// One word of the sentence of a list that fills itself: what it says now, and what it can say.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { ArrowDown01Icon, Tick02Icon } from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import type { AutoRule, OwnSource } from '$lib/api';
	import { DAYS, DONE, ruleName, type Slot } from '$lib/autolist';
	import { Input } from '$lib/components/ui/input';
	import * as Popover from '$lib/components/ui/popover';
	import { t } from '$lib/i18n.svelte';
	import AuraLoader from './AuraLoader.svelte';

	let {
		slot,
		source,
		onpick,
		onremove
	}: {
		slot: Slot;
		source: OwnSource;
		onpick: (rule: AutoRule | null) => void;
		/** Only a word that was added can go. */
		onremove?: () => void;
	} = $props();

	let open = $state(false);
	let query = $state('');
	let choices = $state.raw<AutoRule[] | null>(null);
	const searchable = $derived(slot.kind === 'genre' || slot.kind === 'artist');

	async function cards(view: 'genres' | 'artists' | 'years', words = '') {
		const sort = view === 'years' ? 'name' : 'songs';
		const { token } = await api.ownFind({ source, view, query: words || undefined, sort, desc: true });
		const rows = await api.ownRows(token, 0, view === 'years' ? 500 : 80);
		return rows.flatMap((r) => (typeof r === 'object' && 'card' in r ? [r.card] : []));
	}
	async function ask(words: string): Promise<AutoRule[]> {
		switch (slot.kind) {
			case 'genre':
			case 'artist': {
				const by = slot.kind;
				const all = await cards(by === 'genre' ? 'genres' : 'artists', words);
				return all.map(({ item }) => ({ by, id: item.id, name: item.title }));
			}
			case 'sound': {
				const formats = await api.ownFormats(source);
				return ['hires', 'lossless', ...formats].map((is) => ({ by: 'sound', is }));
			}
			case 'done':
				return DONE.map((what) => ({ by: 'done', what }));
			case 'added':
				return DAYS.map((days) => ({ by: 'added', days }));
			case 'years': {
				const years = (await cards('years')).map((c) => c.year || Number(c.item.title)).filter(Boolean);
				const tens = [...new Set(years.map((y) => y - (y % 10)))];
				return [
					...tens.map((from): AutoRule => ({ by: 'years', from, to: from + 9 })),
					...years.map((y): AutoRule => ({ by: 'years', from: y, to: y }))
				];
			}
		}
	}
	let turn = 0;
	$effect(() => {
		if (!open) return;
		const mine = ++turn;
		const words = query.trim();
		const wait = setTimeout(
			() =>
				ask(words)
					.then((all) => mine === turn && (choices = all))
					.catch(() => mine === turn && (choices = [])),
			words ? 120 : 0
		);
		return () => clearTimeout(wait);
	});

	const said = $derived(slot.rule ? ruleName(slot.rule, t) : t(`own.auto.any_${slot.kind}`));
	const same = (rule: AutoRule | null) => JSON.stringify(rule) === JSON.stringify(slot.rule);
	function pick(rule: AutoRule | null) {
		open = false;
		query = '';
		onpick(rule);
	}
</script>

{#snippet choice(rule: AutoRule | null, label: string)}
	{@const on = same(rule)}
	<button
		class="flex w-full cursor-pointer items-center justify-between gap-3 rounded-xl px-3 py-2 text-left hover:bg-accent/20 {on
			? 'text-primary'
			: ''}"
		aria-pressed={on}
		onclick={() => pick(rule)}
	>
		<span class="min-w-0 first-letter:uppercase [overflow-wrap:anywhere]">{label}</span>
		{#if on}<HugeiconsIcon icon={Tick02Icon} class="h-4 w-4 shrink-0" />{/if}
	</button>
{/snippet}

<Popover.Root bind:open>
	<Popover.Trigger>
		{#snippet child({ props })}
			<button
				{...props}
				class="inline-flex max-w-full cursor-pointer items-center gap-2 rounded-2xl border border-primary/50 bg-primary/12 px-4 py-1.5 text-left text-primary hover:bg-primary/20"
				aria-label="{t(`own.auto.${slot.kind}`)}: {said}"
			>
				<span class="min-w-0 [overflow-wrap:anywhere]">{said}</span>
				<HugeiconsIcon icon={ArrowDown01Icon} class="h-5 w-5 shrink-0" />
			</button>
		{/snippet}
	</Popover.Trigger>
	<Popover.Content side="bottom" align="start" class="w-80 gap-2 p-2">
		{#if searchable}
			<Input bind:value={query} placeholder={t('own.auto.find')} aria-label={t('own.auto.find')} />
		{/if}
		<div class="flex max-h-[min(20rem,45vh)] flex-col overflow-y-auto">
			{#if !query.trim()}{@render choice(null, t(`own.auto.any_${slot.kind}`))}{/if}
			{#if !choices}
				<div class="flex justify-center py-4"><AuraLoader class="h-5 w-5" /></div>
			{:else}
				{#each choices as rule (JSON.stringify(rule))}
					{@render choice(rule, ruleName(rule, t))}
				{/each}
			{/if}
		</div>
		{#if onremove}
			<button
				class="cursor-pointer rounded-xl border-t px-3 py-2 text-left text-destructive hover:bg-destructive/10"
				onclick={() => {
					open = false;
					onremove();
				}}>{t('own.auto.remove')}</button
			>
		{/if}
	</Popover.Content>
</Popover.Root>
