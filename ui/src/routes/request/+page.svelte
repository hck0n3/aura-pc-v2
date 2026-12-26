<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// "Ask for music": a sentence, and it starts playing. The page is a stage: the photo behind it is the
	// idea pointed at, then what is asked for. What it does is Aura Android's (`AuraMusicRequest.kt`).
	import { onMount } from 'svelte';
	import { fade } from 'svelte/transition';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Cancel01Icon, HistoryIcon, SparklesIcon } from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import IdeaRow, { type IdeaCard } from '$lib/components/IdeaRow.svelte';
	import RequestResult from '$lib/components/RequestResult.svelte';
	import RequestSuggest from '$lib/components/RequestSuggest.svelte';
	import StagePhoto from '$lib/components/StagePhoto.svelte';
	import * as api from '$lib/api';
	import { coverMissed } from '$lib/cover';
	import { isGuest } from '$lib/guest';
	import { findPhotos, photoOfArtist, photos } from '$lib/ideaphotos.svelte';
	import { auth, playback } from '$lib/player.svelte';
	import { ask, connectRequest, covers, request } from '$lib/request.svelte';
	import { askAgain, chipFixed, ideas, refinements, type Idea } from '$lib/request';
	import { thumb } from '$lib/thumb';
	import { t, type TranslationKey } from '$lib/i18n.svelte';

	const FOCUS: [api.MusicFocus, TranslationKey][] = [
		['all', 'request.focus_all'],
		['familiar', 'request.focus_familiar'],
		['discover', 'request.focus_discover']
	];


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

	// The singer of the first idea, as it was offered: the song may change while the page is open.
	const singerId = playback.now?.artistRuns?.find((r) => r.id)?.id ?? playback.now?.artistId;
	let singerPhoto = $state<string>();
	onMount(() => {
		void connectRequest();
		if (offered[0].artist) void photoOfArtist(singerId).then((url) => (singerPhoto = url));
		return findPhotos(offered, singerId);
	});
	const cards = $derived(
		offered.map((idea): IdeaCard => ({
			key: idea.key,
			text: say(idea),
			photo: idea.artist ? singerPhoto : photos.of[idea.key]?.url
		}))
	);
	const open = $derived(cards.filter((c) => !asked.includes(c.text.toLowerCase())));
	let pointed = $state<string>();
	/** The idea of the hour until another is pointed at. */
	const chosen = $derived(
		open.find((c) => c.key === pointed) ?? open.find((c) => c.key !== offered[0].key) ?? open[0]
	);

	// Behind a search and its result: the idea's own photo, else that of who opens the list.
	const said = $derived(working ? request.last : (found?.said ?? ''));
	const idea = $derived(cards.find((c) => c.text === said.trim())?.photo);
	const opener = $derived(working ? undefined : found?.songs[0]);
	let openerPhoto = $state<string>();
	$effect(() => {
		const id = idea ? undefined : opener?.artist_id;
		openerPhoto = undefined;
		if (!id) return;
		let gone = false;
		void photoOfArtist(id).then((url) => !gone && (openerPhoto = url));
		return () => (gone = true);
	});
	const resting = $derived(chosen?.photo ?? cards.find((c) => c.photo)?.photo);
	const backdrop = $derived(
		working ? (idea ?? resting) : found ? (idea ?? openerPhoto ?? opener?.thumbnail) : resting
	);
	const TILES = 9;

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

{#snippet kicker(text: string)}
	<p class="flex items-center gap-2 text-xs font-bold uppercase tracking-[0.14em] text-foreground/85">
		<HugeiconsIcon icon={SparklesIcon} class="h-4 w-4 text-primary" />
		{text}
	</p>
{/snippet}

{#snippet filters()}
	<div class="flex flex-wrap gap-2" role="radiogroup" aria-label={t('request.label')}>
		{#each FOCUS as [focus, label] (focus)}
			<button
				role="radio"
				aria-checked={request.focus === focus}
				onclick={() => choose(focus)}
				class="cursor-pointer rounded-full px-4.5 py-2 text-sm font-semibold transition-colors {request.focus ===
				focus
					? 'bg-primary text-primary-foreground'
					: 'bg-foreground/15 text-foreground/90 hover:bg-foreground/25'}"
			>
				{t(label)}
			</button>
		{/each}
	</div>
{/snippet}

{#snippet adjust()}
	<div class="mt-7 flex flex-col gap-3">
		{@render filters()}
		<div class="flex flex-wrap gap-2">
			{#each found ? refinements(found, artist) : [] as idea (idea.key)}
				<button
					onclick={() => refine(idea)}
					class="stage-glass cursor-pointer rounded-full px-4 py-2 text-sm font-semibold hover:bg-foreground/15!"
				>
					{say(idea)}
				</button>
			{/each}
		</div>
	</div>
{/snippet}

{#snippet trouble()}
	{#if phase.kind === 'empty' || phase.kind === 'unreachable'}
		<div class="stage-glass mt-6 flex max-w-[52rem] flex-wrap items-center gap-3 rounded-2xl px-5 py-4">
			<p class="min-w-60 flex-1 text-sm font-medium" role="status">
				{t(
					phase.kind === 'empty'
						? 'request.empty'
						: signedOut
							? 'request.refused'
							: 'request.unreachable'
				)}
			</p>
			{#if phase.kind === 'unreachable'}
				{#if signedOut && !isGuest}
					<Button size="sm" onclick={() => api.loginWebview()}>{t('common.sign_in_google')}</Button>
				{/if}
				<Button variant="secondary" size="sm" onclick={() => ask(request.last)}>
					{t('common.retry')}
				</Button>
			{/if}
		</div>
	{/if}
{/snippet}

<div class="relative isolate flex min-h-full flex-col px-6 pt-12 {found && !working ? '' : 'pb-6 short:pb-3'} short:pt-6">
	<StagePhoto url={backdrop} />

	{#if phase.kind === 'working'}
		{@render kicker(t('request.searching'))}
		<h1
			{@attach fitName(request.last || t('request.working'), 3)}
			class="mt-3 max-w-[14em] pb-[0.12em] first-letter:uppercase text-balance font-heading text-5xl font-black leading-[1.02] tracking-[-0.035em] xl:text-7xl 2xl:text-8xl"
		>
			{request.last || t('request.working')}
		</h1>
		<div class="mt-6 max-w-[40rem]" role="status">
			<p class="mb-3 text-lg font-semibold">
				{phase.total
					? t('request.working_count', { done: phase.done, total: phase.total })
					: t('request.working')}
			</p>
			<div class="h-2 overflow-hidden rounded-full bg-foreground/20">
				{#if phase.total}
					<div
						class="h-full rounded-full bg-primary transition-[width] duration-300"
						style="width:{(100 * phase.done) / phase.total}%"
					></div>
				{:else}
					<div class="request-sweep h-full w-1/3 rounded-full bg-primary"></div>
				{/if}
			</div>
		</div>
		<div class="mb-10 mt-7">
			<button
				onclick={() => api.cancelMusicRequest()}
				class="stage-glass flex h-12 cursor-pointer items-center gap-2 rounded-full px-6 font-semibold hover:bg-foreground/15!"
			>
				<HugeiconsIcon icon={Cancel01Icon} class="h-4 w-4" />
				{t('request.cancel')}
			</button>
		</div>
		<div class="mt-auto">
			<h2 class="mb-3 font-heading text-xl font-extrabold tracking-tight">{t('request.seen_label')}</h2>
			<div class="grid grid-cols-5 gap-4 lg:grid-cols-9">
				{#each { length: TILES } as _, i (i)}
					{@const song = request.now.seen?.[i]}
					<div class="min-w-0 {i > 4 ? 'max-lg:hidden' : ''}">
						<div class="stage-glass aspect-square overflow-hidden rounded-2xl {song ? '' : 'animate-pulse bg-foreground/15!'}">
							{#if song}
								<img
									src={thumb(song.thumbnail, 320)}
									alt=""
									draggable="false"
									onerror={coverMissed}
									in:fade={{ duration: 300 }}
									class="h-full w-full object-cover"
								/>
							{/if}
						</div>
						<p class="mt-2.5 min-h-5 text-sm font-bold [overflow-wrap:anywhere]" {@attach fitName(song?.title ?? '')}>{song?.title}</p>
						<p class="h-4.5 truncate text-xs text-foreground/70">{song?.artists}</p>
					</div>
				{/each}
			</div>
		</div>
	{:else if found}
		<RequestResult {found} {adjust} />
		{@render trouble()}
		<div class="mt-auto pt-8">
			<h2 class="mb-2 font-heading text-xl font-extrabold tracking-tight">
				{t('request.something_else')}
			</h2>
			<IdeaRow cards={open} onpick={send} />
		</div>
		<div class="sticky bottom-0 z-10 -mx-6 bg-gradient-to-t from-background via-background/70 to-transparent px-6 pb-2 pt-5">
			<RequestSuggest docked bind:value={request.field} onsend={() => ask(request.field)} />
		</div>
	{:else}
		{@render kicker(t('request.label'))}
		<h1
			class="mt-3 text-balance font-heading text-6xl font-black leading-[0.98] tracking-[-0.04em] xl:text-8xl"
		>
			{t('request.stage_title')}
		</h1>
		<p class="mb-8 mt-3 text-xl short:mb-5 font-medium text-foreground/85">{t('request.card_subtitle')}</p>
		<RequestSuggest bind:value={request.field} onsend={() => ask(request.field)} />
		<div class="mt-4">{@render filters()}</div>
		{@render trouble()}
		{#if request.now.history.length}
			<section class="mt-7 flex max-w-[60rem] flex-wrap items-center gap-2.5">
				<h2 class="mr-1 text-sm font-semibold text-foreground/80">{t('request.recent_label')}</h2>
				{#each request.now.history as text (text)}
					<div class="stage-glass group flex max-w-80 items-center rounded-full">
						<button
							onclick={() => send(text)}
							class="flex min-w-0 cursor-pointer items-center gap-2.5 py-1 pl-1 text-sm font-semibold"
						>
							{#if covers.of[text]}
								<img
									src={thumb(covers.of[text], 96)}
									alt=""
									draggable="false"
									onerror={coverMissed}
									class="h-8 w-8 shrink-0 rounded-full object-cover"
								/>
							{:else}
								<span class="grid h-8 w-8 shrink-0 place-items-center rounded-full bg-foreground/10">
									<HugeiconsIcon icon={HistoryIcon} class="h-4 w-4" />
								</span>
							{/if}
							<span class="truncate">{text}</span>
						</button>
						<button
							onclick={() => api.forgetMusicRequest(text)}
							aria-label={t('request.remove_entry')}
							title={t('request.remove_entry')}
							class="mx-1 grid h-7 w-7 shrink-0 cursor-pointer place-items-center rounded-full text-foreground/60 hover:bg-foreground/15 hover:text-foreground"
						>
							<HugeiconsIcon icon={Cancel01Icon} class="h-3.5 w-3.5" />
						</button>
					</div>
				{/each}
				<Button variant="link" size="sm" onclick={() => api.forgetMusicRequest()}>
					{t('request.clear_history')}
				</Button>
			</section>
		{/if}
		<div class="mt-auto pt-8 short:pt-5">
			<IdeaRow
				cards={open}
				selected={chosen?.key}
				onselect={(key) => (pointed = key)}
				onpick={send}
			/>
		</div>
	{/if}
</div>

<style>
	/* A search that cannot say how far it is. */
	.request-sweep {
		animation: sweep 1.4s ease-in-out infinite alternate;
	}
	@keyframes sweep {
		to {
			transform: translateX(200%);
		}
	}
</style>
