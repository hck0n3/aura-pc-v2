<script lang="ts">
	// The text field of "Ask for music", with the artists and songs that fit the name being typed. A
	// pick is written into the sentence ("something like " + "Marc Anthony"), which can go on.
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { ArrowUp02Icon, Mic01Icon, SparklesIcon } from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import { Button } from '$lib/components/ui/button';
	import {
		cancelDictation,
		connectDictation,
		dictate,
		dictation,
		finishDictation
	} from '$lib/dictation.svelte';
	import { thumb } from '$lib/thumb';
	import { t, type TranslationKey } from '$lib/i18n.svelte';

	let {
		value = $bindable(''),
		busy = false,
		onsend
	}: { value?: string; busy?: boolean; onsend: () => void } = $props();

	const WAIT_MS = 300;

	let found = $state.raw<api.MusicSuggestion[]>([]);
	let active = $state(-1);
	/** The text as the last pick left it: that name is not looked up again. */
	let picked = '';
	let timer: ReturnType<typeof setTimeout> | undefined;
	let turn = 0;
	let input: HTMLInputElement;

	function close() {
		clearTimeout(timer);
		turn += 1;
		found = [];
		active = -1;
	}

	// Rows stay while the next letter is looked up.
	function typed(e: Event & { currentTarget: HTMLInputElement }) {
		clearTimeout(timer);
		const text = e.currentTarget.value;
		if (!text.trim() || e.currentTarget.selectionStart !== text.length) return close();
		const mine = ++turn;
		timer = setTimeout(async () => {
			const next = await api.suggestForMusicRequest(text, picked).catch(() => []);
			if (mine !== turn) return;
			found = next;
			active = -1;
		}, WAIT_MS);
	}

	function pick(suggestion: api.MusicSuggestion) {
		value = picked = suggestion.text;
		close();
		input.focus();
	}

	function send() {
		close();
		cancelDictation();
		onsend();
	}

	/** The offer to download the recognizer is open. */
	let offering = $state(false);
	const model = $derived(dictation.model);
	const talking = $derived(dictation.stage !== 'off');

	onMount(() => {
		connectDictation();
		return cancelDictation;
	});
	// A search that starts another way ends the dictation.
	$effect(() => {
		if (busy) cancelDictation();
	});

	function talk() {
		close();
		if (talking) return finishDictation();
		dictation.trouble = null;
		if (model?.kind !== 'ready') offering = !offering;
		else {
			offering = false;
			dictate(
				(text) => (value = text),
				(text) => {
					value = text;
					send();
				}
			);
		}
	}

	const PROBLEMS: Record<string, TranslationKey> = {
		network: 'request.voice_network',
		disk: 'request.voice_disk',
		verify: 'request.voice_download_failed',
		failed: 'request.voice_download_failed'
	};
	const mb = (bytes: number) => `${Math.round(bytes / 1e6)} MB`;

	function onkeydown(e: KeyboardEvent) {
		if (e.key === 'Escape' && found.length) {
			e.preventDefault();
			close();
		} else if (e.key === 'Enter' && active >= 0) {
			e.preventDefault();
			pick(found[active]);
		} else if ((e.key === 'ArrowDown' || e.key === 'ArrowUp') && found.length) {
			e.preventDefault();
			const n = found.length;
			active = e.key === 'ArrowDown' ? (active + 1) % n : (active <= 0 ? n : active) - 1;
		}
	}
</script>

<!-- From anywhere: the microphone button has the focus while they talk. -->
<svelte:window onkeydown={(e) => e.key === 'Escape' && cancelDictation()} />

<form
	class="relative max-w-3xl"
	onsubmit={(e) => {
		e.preventDefault();
		// While they talk, sending is saying that they are done.
		if (talking) finishDictation();
		else send();
	}}
	onfocusout={(e) => {
		if (!e.currentTarget.contains(e.relatedTarget as Node | null)) close();
	}}
>
	<HugeiconsIcon
		icon={SparklesIcon}
		class="pointer-events-none absolute left-5 top-1/2 h-5 w-5 -translate-y-1/2 text-primary"
	/>
	<!-- svelte-ignore a11y_autofocus -->
	<input
		bind:this={input}
		bind:value
		autofocus
		disabled={busy}
		placeholder={t('request.hint')}
		aria-label={t('request.label')}
		autocomplete="off"
		role="combobox"
		aria-expanded={found.length > 0}
		aria-controls="request-names"
		aria-autocomplete="list"
		aria-activedescendant={active >= 0 ? `request-name-${active}` : undefined}
		oninput={typed}
		{onkeydown}
		class="h-14 w-full rounded-full border border-input bg-input/30 pl-14 {model && model.kind !== 'unsupported'
			? 'pr-28'
			: 'pr-16'} text-base outline-none transition-colors placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:opacity-60"
	/>
	{#if model && model.kind !== 'unsupported'}
		<button
			type="button"
			onclick={talk}
			disabled={busy}
			aria-pressed={talking}
			aria-label={t(talking ? 'request.voice_done' : 'request.voice')}
			title={t(talking ? 'request.voice_done' : 'request.voice')}
			class="absolute right-14 top-2 grid h-10 w-10 cursor-pointer place-items-center rounded-full transition-colors disabled:pointer-events-none disabled:opacity-40 {talking
				? 'bg-primary/20 text-primary'
				: 'text-muted-foreground hover:bg-muted hover:text-foreground'}"
		>
			{#if talking}
				<span
					class="absolute inset-0 rounded-full bg-primary/25 transition-transform duration-100"
					style="transform: scale({1 + dictation.level * 0.6})"
					aria-hidden="true"
				></span>
			{/if}
			<HugeiconsIcon icon={Mic01Icon} class="relative h-5 w-5" />
		</button>
	{/if}
	<button
		disabled={busy || !value.trim()}
		aria-label={t('request.send')}
		title={t('request.send')}
		class="absolute right-2 top-2 grid h-10 w-10 cursor-pointer place-items-center rounded-full bg-primary text-primary-foreground transition-opacity disabled:pointer-events-none disabled:opacity-40"
	>
		<HugeiconsIcon icon={ArrowUp02Icon} class="h-5 w-5" />
	</button>
	{#if found.length}
		<div
			id="request-names"
			role="listbox"
			aria-label={t('request.label')}
			class="absolute inset-x-0 top-full z-20 mt-2 overflow-hidden rounded-2xl border bg-popover p-1.5 text-popover-foreground shadow-lg"
		>
			{#each found as name, i (name.kind + name.text + i)}
				<!-- Mousedown is held back so the field keeps the focus. -->
				<button
					type="button"
					id="request-name-{i}"
					role="option"
					aria-selected={i === active}
					tabindex="-1"
					onmousedown={(e) => e.preventDefault()}
					onclick={() => pick(name)}
					class="flex w-full cursor-pointer items-center gap-3 rounded-xl px-2.5 py-1.5 text-left hover:bg-muted {i ===
					active
						? 'bg-muted'
						: ''}"
				>
					<img
						src={thumb(name.thumbnail, 96)}
						alt=""
						class="h-10 w-10 shrink-0 object-cover {name.kind === 'artist'
							? 'rounded-full'
							: 'rounded-md'}"
					/>
					<span class="min-w-0">
						<span class="block truncate text-sm font-medium">{name.title}</span>
						{#if name.artists}
							<span class="block truncate text-xs text-muted-foreground">{name.artists}</span>
						{/if}
					</span>
				</button>
			{/each}
		</div>
	{/if}
</form>

<!-- What the microphone is doing, or what it needs. -->
<div class="max-w-3xl" aria-live="polite">
	{#if talking}
		<div class="mt-3 flex items-center gap-3 px-5 text-sm">
			<p class="flex-1 text-foreground/80">
				{t(dictation.stage === 'opening' ? 'request.voice_opening' : 'request.voice_listening')}
			</p>
			<Button variant="ghost" size="sm" onclick={cancelDictation}>{t('request.cancel')}</Button>
			<Button size="sm" onclick={finishDictation}>{t('request.voice_done')}</Button>
		</div>
	{:else if dictation.trouble}
		<p class="mt-3 px-5 text-sm text-muted-foreground">
			{t(`request.voice_${dictation.trouble}` as TranslationKey)}
		</p>
	{:else if offering && model?.kind === 'missing'}
		<div class="mt-3 rounded-2xl border bg-card p-5 text-card-foreground">
			<p class="font-semibold">{t('request.voice_get_title')}</p>
			<p class="mt-1 text-sm text-muted-foreground">
				{model.error
					? t(PROBLEMS[model.error])
					: t('request.voice_get_body', { size: mb(model.size) })}
			</p>
			<div class="mt-4 flex gap-2">
				<Button size="sm" onclick={() => api.downloadSpeechModel()}>{t('request.voice_get')}</Button>
				<Button variant="ghost" size="sm" onclick={() => (offering = false)}>
					{t('request.voice_later')}
				</Button>
			</div>
		</div>
	{:else if model?.kind === 'downloading'}
		{@const percent = Math.floor((model.done / model.size) * 100)}
		<div class="mt-3 flex items-center gap-4 rounded-2xl border bg-card p-5">
			<div class="flex-1">
				<p class="text-sm">{t('request.voice_downloading', { percent })}</p>
				<div class="mt-2 h-1.5 overflow-hidden rounded-full bg-muted">
					<div class="h-full bg-primary" style="width: {percent}%"></div>
				</div>
			</div>
			<Button variant="ghost" size="sm" onclick={() => api.cancelSpeechModel()}>
				{t('request.cancel')}
			</Button>
		</div>
	{:else if offering && model?.kind === 'ready'}
		<p class="mt-3 px-5 text-sm text-muted-foreground">{t('request.voice_ready')}</p>
	{/if}
</div>
