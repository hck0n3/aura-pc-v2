<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// The text field of "Ask for music", with the artists and songs that fit the name being typed. A
	// pick is written into the sentence ("something like " + "Marc Anthony"), which can go on.
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Mic01Icon, SparklesIcon } from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import { Button } from '$lib/components/ui/button';
	import PlayBadge from './PlayBadge.svelte';
	import {
		cancelDictation,
		connectDictation,
		dictate,
		dictation,
		finishDictation
	} from '$lib/dictation.svelte';
	import { thumb } from '$lib/thumb';
	import { t, type TranslationKey } from '$lib/i18n.svelte';
	import { liquid } from '$lib/liquid';

	let {
		value = $bindable(''),
		busy = false,
		docked = false,
		onsend
	}: {
		value?: string;
		busy?: boolean;
		/** At the foot of the page, under a result: the names open upwards and the focus stays put. */
		docked?: boolean;
		onsend: () => void;
	} = $props();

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
		const text = e.currentTarget.value;
		if (!text.trim() || e.currentTarget.selectionStart !== text.length) return close();
		look(text);
	}

	function look(text: string) {
		clearTimeout(timer);
		const mine = ++turn;
		timer = setTimeout(async () => {
			const next = await api.suggestForMusicRequest(text, picked).catch(() => []);
			if (mine !== turn) return;
			found = next;
			active = -1;
		}, WAIT_MS);
	}

	function pick(suggestion: api.MusicSuggestion) {
		cancelDictation();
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

	let gone = false;
	onMount(() => {
		connectDictation();
		return () => {
			gone = true;
			cancelDictation();
		};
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
				(text) => {
					value = text;
					if (text.trim()) look(text);
				},
				async (text) => {
					close();
					value = text;
					const written = await api.heardMusicRequest(text).catch(() => text);
					// They went on by hand, or left.
					if (gone || value !== text) return;
					value = written;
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

	// While they talk, sending is saying that they are done.
	function submit() {
		if (talking) finishDictation();
		else if (value.trim()) send();
	}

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
	class="stage-glass relative flex h-[4.5rem] items-center gap-1 rounded-full pl-6 pr-2 transition-shadow focus-within:ring-2 focus-within:ring-ring/60 {docked
		? ''
		: 'max-w-[52rem]'}"
	onsubmit={(e) => {
		e.preventDefault();
		submit();
	}}
	onfocusout={(e) => {
		if (!e.currentTarget.contains(e.relatedTarget as Node | null)) close();
	}}
>
	<HugeiconsIcon
		icon={SparklesIcon}
		class="pointer-events-none h-5 w-5 shrink-0 text-primary"
	/>
	<!-- svelte-ignore a11y_autofocus -->
	<input
		bind:this={input}
		bind:value
		autofocus={!docked}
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
		class="h-full min-w-0 flex-1 bg-transparent px-3 text-lg outline-none placeholder:text-foreground/60 disabled:opacity-60"
	/>
	{#if model && model.kind !== 'unsupported'}
		<button
			type="button"
			onclick={talk}
			disabled={busy}
			aria-pressed={talking}
			aria-label={t(talking ? 'request.voice_done' : 'request.voice')}
			title={t(talking ? 'request.voice_done' : 'request.voice')}
			class="relative grid h-11 w-11 shrink-0 cursor-pointer place-items-center rounded-full transition-colors disabled:pointer-events-none disabled:opacity-40 {talking
				? 'bg-primary/20 text-primary'
				: 'text-foreground/85 hover:bg-foreground/10 hover:text-foreground'}"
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
	<PlayBadge
		label={t('request.send')}
		disabled={busy || !(value.trim() || talking)}
		class="h-14 w-14"
		onclick={submit}
	/>
	{#if found.length}
		<div
			id="request-names"
			role="listbox"
			aria-label={t('request.label')}
			data-glass
			{@attach liquid}
			class="absolute inset-x-0 {docked
				? 'bottom-full mb-2'
				: 'top-full mt-2'} z-20 overflow-hidden rounded-2xl border bg-popover p-1.5 text-popover-foreground shadow-lg"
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
					<span class="min-w-0 flex-1">
						<span class="block text-sm font-medium [overflow-wrap:anywhere]" {@attach fitName(name.title)}>{name.title}</span>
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
<div class="max-w-[52rem]" aria-live="polite">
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
