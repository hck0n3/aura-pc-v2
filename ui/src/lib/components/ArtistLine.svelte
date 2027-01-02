<script lang="ts">
	import { goto } from '$app/navigation';
	import { isLocalId, type ArtistRun } from '$lib/api';
	import { linked as links } from '$lib/songlinks';
	import { artistPageHref, openOwnArtist, ownLinks } from '$lib/ownlinks';
	import Marquee from './Marquee.svelte';

	let {
		runs,
		text,
		marquee = false,
		onopen,
		own,
		class: cls = ''
	}: {
		/** Per-run artist links; when empty the line renders as plain `text`. */
		runs?: ArtistRun[];
		/** The flattened artist line, used as fallback and as the truncation source. */
		text: string;
		/** Scroll the line instead of truncating it, when it doesn't fit (player bar only). */
		marquee?: boolean;
		/** What the line does as a whole when no name in it carries a link. */
		onopen?: () => void;
		/** The song's id. One of the user's own has its artists asked for when the line is pointed at. */
		own?: string;
		class?: string;
	} = $props();

	const mine = $derived(own && isLocalId(own) ? own : undefined);
	let found = $state.raw<{ id: string; runs: ArtistRun[] } | null>(null);
	const linked = $derived(
		links(runs) ?? (found && found.id === mine ? links(found.runs) : undefined)
	);
	const open = $derived(onopen ?? (mine ? () => openOwnArtist(mine) : undefined));
	async function look() {
		const id = mine;
		if (!id || linked) return;
		const got = await ownLinks(id);
		if (got) found = { id, runs: got.artistRuns };
	}
</script>

{#snippet line()}
	{#if linked}
		{#each linked as run}
			{#if run.id}
				<button
					class="cursor-pointer text-left hover:text-foreground hover:underline"
					onclick={(e) => {
						e.stopPropagation();
						goto(artistPageHref(run.id!));
					}}
				>
					{run.text}
				</button>
			{:else}
				{run.text}
			{/if}
		{/each}
	{:else if open && text}
		<button
			class="cursor-pointer text-left hover:text-foreground hover:underline"
			onpointerenter={look}
			onclick={(e) => {
				e.stopPropagation();
				open();
			}}
		>
			{text}
		</button>
	{:else}
		{text}
	{/if}
{/snippet}

{#if marquee}
	<!-- Its own Marquee, so a long title scrolling above doesn't drag a short artist line with it. -->
	<Marquee {text} class="min-w-0 {cls}">{@render line()}</Marquee>
{:else}
	<span class="min-w-0 truncate {cls}">{@render line()}</span>
{/if}
