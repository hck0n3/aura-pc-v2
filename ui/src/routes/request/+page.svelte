<script lang="ts">
	// "Ask for music": a sentence, and it starts playing. The same page as Aura Android's.
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Cancel01Icon, HistoryIcon, Loading03Icon } from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import RequestResult from '$lib/components/RequestResult.svelte';
	import RequestSuggest from '$lib/components/RequestSuggest.svelte';
	import * as api from '$lib/api';
	import { isGuest } from '$lib/guest';
	import { auth, playback } from '$lib/player.svelte';
	import { ask, connectRequest, request } from '$lib/request.svelte';
	import { askAgain, chipFixed, ideas, refinements, type Idea } from '$lib/request';
	import { t, type TranslationKey } from '$lib/i18n.svelte';

	const FOCUS: [api.MusicFocus, TranslationKey][] = [
		['all', 'request.focus_all'],
		['familiar', 'request.focus_familiar'],
		['discover', 'request.focus_discover']
	];

	onMount(connectRequest);

	const found = $derived(request.now.found);
	const phase = $derived(request.now.phase);
	const working = $derived(phase.kind === 'working');
	const signedOut = $derived(!auth.account?.signedIn);
	const singer = () =>
		playback.now?.artistRuns?.find((r) => r.id)?.text ||
		playback.now?.artists?.split(/[,&]| y /)[0].trim() ||
		undefined;
	const artist = $derived(singer());
	// Chosen once per visit: ideas that move while being read cannot be clicked.
	const offered = ideas(singer(), new Date().getHours());
	const say = (idea: Idea) => t(idea.key, idea.artist ? { artist: idea.artist } : undefined);
	const asked = $derived(request.now.history.map((h) => h.toLowerCase()));

	function send(text: string) {
		if (working) return;
		request.field = text;
		ask(text);
	}

	/** Adjust the result. The field is emptied: what it says is not the request any more. */
	function refine(idea: Idea) {
		request.field = '';
		ask(say(idea));
	}

	/** A filter was picked during a search: it is asked for once that search ends. */
	let refocus = false;
	function choose(focus: api.MusicFocus) {
		if (working || !chipFixed(found, request.field)) request.focus = focus;
		if (working) refocus = true;
		else again();
	}
	function again() {
		const text = askAgain(found, request.focus, request.field);
		if (text) ask(text);
	}

	let was: { working: boolean; id?: string } = { working: false };
	$effect(() => {
		const now = { working, id: found?.sourceId };
		if (was.working && !now.working && refocus) {
			refocus = false;
			if (now.id !== was.id) again();
			else if (found && !chipFixed(found, request.field)) request.focus = found.chip;
		}
		was = now;
	});
</script>

<div class="px-6 pb-10 pt-8">
	<h1 class="font-heading text-4xl font-black tracking-[-0.03em]">{t('request.label')}</h1>
	<p class="mb-6 mt-1 text-foreground/70">{t('request.card_subtitle')}</p>

	<RequestSuggest bind:value={request.field} busy={working} onsend={() => ask(request.field)} />

	<div class="mt-4 flex flex-wrap items-center gap-2">
		<div class="flex gap-2" role="radiogroup" aria-label={t('request.label')}>
			{#each FOCUS as [focus, label] (focus)}
				<button
					role="radio"
					aria-checked={request.focus === focus}
					onclick={() => choose(focus)}
					class="cursor-pointer rounded-full px-3.5 py-1.5 text-sm font-medium transition-colors {request.focus ===
					focus
						? 'bg-primary text-primary-foreground'
						: 'bg-foreground/5 text-foreground/75 hover:bg-foreground/10 hover:text-foreground'}"
				>
					{t(label)}
				</button>
			{/each}
		</div>
		{#if found && !working}
			<span class="mx-1 h-5 w-px bg-border" aria-hidden="true"></span>
			{#each refinements(found, artist) as idea (idea.key)}
				<Button variant="outline" size="sm" onclick={() => refine(idea)}>{say(idea)}</Button>
			{/each}
		{/if}
	</div>

	{#if phase.kind === 'empty'}
		<p class="mt-6 text-sm text-muted-foreground" role="status">{t('request.empty')}</p>
	{:else if phase.kind === 'unreachable'}
		<div class="mt-6 flex items-center gap-4">
			<p class="text-sm text-muted-foreground" role="status">
				{t(signedOut ? 'request.refused' : 'request.unreachable')}
			</p>
			{#if signedOut && !isGuest}
				<Button size="sm" onclick={() => api.loginWebview()}>{t('common.sign_in_google')}</Button>
			{/if}
			<Button variant="secondary" size="sm" onclick={() => ask(request.last)}>
				{t('common.retry')}
			</Button>
		</div>
	{/if}

	<div class="mt-8 flex flex-col gap-10">
		{#if phase.kind === 'working'}
			<div class="flex items-center gap-4 rounded-2xl bg-foreground/5 px-5 py-6" role="status">
				<HugeiconsIcon icon={Loading03Icon} class="h-6 w-6 shrink-0 animate-spin text-primary" />
				<div class="min-w-0 flex-1">
					<p class="font-semibold">{t('request.working')}</p>
					{#if phase.total}
						<p class="text-sm text-muted-foreground">
							{t('request.working_count', { done: phase.done, total: phase.total })}
						</p>
					{/if}
				</div>
				<Button variant="secondary" onclick={() => api.cancelMusicRequest()}>
					{t('request.cancel')}
				</Button>
			</div>
		{:else if found}
			<RequestResult {found} />
		{/if}

		<div class="grid max-w-4xl grid-cols-2 gap-3 xl:grid-cols-4">
			{#each offered.filter((idea) => !asked.includes(say(idea).toLowerCase())) as idea (idea.key)}
				<button
					onclick={() => send(say(idea))}
					disabled={working}
					class="flex min-h-20 cursor-pointer items-end rounded-2xl bg-gradient-to-br from-primary/25 to-foreground/5 p-4 text-left font-semibold leading-tight transition-colors hover:to-foreground/15 disabled:pointer-events-none disabled:opacity-50"
				>
					{say(idea)}
				</button>
			{/each}
		</div>

		{#if request.now.history.length}
			<section class="max-w-3xl">
				<div class="mb-1 flex items-center justify-between">
					<h2 class="font-heading text-xl font-bold">{t('request.recent_label')}</h2>
					<Button variant="link" onclick={() => api.forgetMusicRequest()}>
						{t('request.clear_history')}
					</Button>
				</div>
				{#each request.now.history as text (text)}
					<div class="group flex items-center rounded-xl hover:bg-muted/50">
						<button
							onclick={() => send(text)}
							disabled={working}
							class="flex min-w-0 flex-1 cursor-pointer items-center gap-3 px-3 py-2.5 text-left"
						>
							<HugeiconsIcon icon={HistoryIcon} class="h-4 w-4 shrink-0 text-muted-foreground" />
							<span class="truncate text-sm font-medium">{text}</span>
						</button>
						<button
							onclick={() => api.forgetMusicRequest(text)}
							aria-label={t('request.remove_entry')}
							title={t('request.remove_entry')}
							class="invisible mr-2 grid h-8 w-8 shrink-0 cursor-pointer place-items-center rounded-full text-muted-foreground hover:bg-muted hover:text-foreground group-focus-within:visible group-hover:visible"
						>
							<HugeiconsIcon icon={Cancel01Icon} class="h-4 w-4" />
						</button>
					</div>
				{/each}
			</section>
		{/if}
	</div>
</div>
