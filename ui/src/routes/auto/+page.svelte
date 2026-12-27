<script lang="ts">
	// A list that fills itself, written as a sentence whose words are chosen: "Songs of Salsa in FLAC
	// that I like". What it holds right now is below, while it is being made and after.
	import { page } from '$app/state';
	import { goto } from '$app/navigation';
	import { untrack } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Add01Icon, Delete02Icon, PlayIcon, ShuffleIcon } from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import type { AutoList, AutoRule, OwnAsk, OwnSource } from '$lib/api';
	import { autoName, inOrder, joint, KINDS, rulesOf, slotsOf, START, type AutoKind, type Slot } from '$lib/autolist';
	import AutoWord from '$lib/components/AutoWord.svelte';
	import AuraLoader from '$lib/components/AuraLoader.svelte';
	import ErrorState from '$lib/components/ErrorState.svelte';
	import OwnSongRow, { tableAt } from '$lib/components/OwnSongRow.svelte';
	import OwnWindow from '$lib/components/OwnWindow.svelte';
	import * as AlertDialog from '$lib/components/ui/alert-dialog';
	import { Button } from '$lib/components/ui/button';
	import * as Popover from '$lib/components/ui/popover';
	import { t } from '$lib/i18n.svelte';
	import { many, OwnList, ownMusic, songsLine, watchOwn } from '$lib/own.svelte';
	import { playback, toast } from '$lib/player.svelte';

	const id = $derived(page.url.searchParams.get('id') ?? '');
	const asked = $derived<OwnSource>(page.url.searchParams.get('source') === 'cloud' ? 'cloud' : 'local');

	/** As it is kept; nothing while it is being made. */
	let kept = $state.raw<AutoList | null>(null);
	let slots = $state.raw<Slot[]>(slotsOf([]));
	/** The name typed. Until there is one, the sentence gives it. */
	let named = $state('');
	let gone = $state(false);
	let ready = $state(false);
	let saving = $state(false);
	let deleting = $state(false);

	function open(list: AutoList | null) {
		kept = list;
		slots = slotsOf(list?.rules ?? []);
		named = list?.title ?? '';
		ready = true;
	}
	$effect(() => {
		const of = id;
		if (untrack(() => kept?.id) === of && of) return;
		ready = gone = false;
		if (!of) return open(null);
		api.ownAutoList(of)
			.then((list) => {
				if (of !== id) return;
				if (list) open(list);
				else gone = true;
			})
			.catch((e) => toast.error(String(e)));
	});

	const source = $derived(kept?.source ?? asked);
	$effect(() => {
		const of = source;
		// Following it reads what it writes.
		return untrack(() => watchOwn(of));
	});
	const rules = $derived(rulesOf(slots));
	const title = $derived(named.trim() || autoName(slots, t) || t('own.auto.new'));
	const changed = $derived(
		!kept || title !== kept.title || JSON.stringify(rules) !== JSON.stringify(rulesOf(slotsOf(kept.rules)))
	);

	const list = new OwnList();
	let seen = -1;
	$effect(() => {
		if (!ready) return;
		const { stale } = ownMusic[source];
		const again = stale !== seen;
		seen = stale;
		const has = (what: string) => rules.some((r) => r.by === 'done' && r.what === what);
		const [sort, desc]: [OwnAsk['sort'], boolean] = has('often')
			? ['plays', true]
			: has('lately')
				? ['heard', true]
				: rules.some((r) => r.by === 'added')
					? ['added', true]
					: ['name', false];
		list.ask({ source, view: 'songs', rules, sort, desc }, again);
	});

	const set = (slot: Slot, rule: AutoRule | null) =>
		(slots = slots.map((s) => (s === slot ? { ...s, rule } : s)));
	const drop = (slot: Slot) => (slots = slots.filter((s) => s !== slot));
	/** The first of the words every sentence has stays, to say "any" with. */
	const fixed = (slot: Slot) =>
		START.includes(slot.kind) && slots.find((s) => s.kind === slot.kind) === slot;
	let adding = $state(false);
	function add(kind: AutoKind) {
		adding = false;
		slots = inOrder([...slots, { kind, rule: null }]);
	}

	async function save() {
		if (!rules.length) return void toast.error(t('own.auto.pick'));
		if (saving) return;
		saving = true;
		const made = !kept;
		const next = { id: kept?.id ?? '', source, title, rules };
		try {
			next.id = await api.ownAutoSave(next);
			open(next);
			toast.success(t(made ? 'own.auto.created' : 'own.auto.saved'));
			if (made) goto(`/auto?id=${next.id}`, { replaceState: true, keepFocus: true, noScroll: true });
		} catch (e) {
			toast.error(String(e));
		} finally {
			saving = false;
		}
	}
	const leave = () => (kept ? open(kept) : history.back());
	async function remove() {
		if (!kept) return;
		try {
			await api.ownAutoDelete(kept.id);
			history.back();
		} catch (e) {
			toast.error(String(e));
		}
	}

	let width = $state(0);
	const table = $derived(tableAt(width, list.total));
	const CHROME = 36;
	function press(i: number, videoId: string, e: MouseEvent | KeyboardEvent) {
		if (e.detail > 1) return;
		if (playback.now?.videoId === videoId) api.togglePause().catch((e) => toast.error(String(e)));
		else list.play(i, false, title);
	}
</script>

<div class="relative p-6">
	<div
		class="page-wash pointer-events-none absolute right-0 top-0 -z-10 h-[30rem]"
		style="background:radial-gradient(60% 90% at 12% 0%, color-mix(in srgb, var(--primary) 26%, transparent), transparent 70%), radial-gradient(45% 80% at 92% 0%, color-mix(in srgb, var(--primary) 18%, transparent), transparent 70%)"
		aria-hidden="true"
	></div>
	{#if gone}
		<p class="py-16 text-center text-sm text-muted-foreground">{t('own.auto.gone')}</p>
	{:else if ready}
		<p class="text-xs font-bold uppercase tracking-[0.16em]">{t('own.auto.kicker')}</p>
		<!-- As tall as its name: the words behind it are what gives it its size. -->
		<h1 class="mt-2 grid font-heading text-5xl font-black leading-[1.05] tracking-[-0.04em] xl:text-6xl">
			<span class="invisible col-start-1 row-start-1 min-h-[1.05em] whitespace-pre-wrap [overflow-wrap:anywhere]"
				>{named || title}&nbsp;</span
			>
			<textarea
				bind:value={named}
				placeholder={title}
				aria-label={t('dialogs.edit_playlist.name_label')}
				rows="1"
				maxlength="200"
				spellcheck="false"
				class="col-start-1 row-start-1 h-full w-full resize-none overflow-hidden bg-transparent outline-none [overflow-wrap:anywhere] placeholder:text-foreground"
				onkeydown={(e) => {
					if (e.key !== 'Enter') return;
					e.preventDefault();
					e.currentTarget.blur();
				}}
			></textarea>
		</h1>

		<div class="mt-6 flex flex-wrap items-center gap-x-3 gap-y-3 text-2xl font-bold xl:text-3xl">
			<span>{t('own.auto.songs')}</span>
			{#each slots as slot, i (i)}
				<span class="flex min-w-0 max-w-full items-center gap-3">
					<span class="shrink-0">{joint(slots, i, t)}</span>
					<AutoWord
						{slot}
						{source}
						onpick={(rule) => set(slot, rule)}
						onremove={fixed(slot) ? undefined : () => drop(slot)}
					/>
				</span>
			{/each}
			<Popover.Root bind:open={adding}>
				<Popover.Trigger>
					{#snippet child({ props })}
						<Button {...props} variant="outline" size="sm" class="gap-2 rounded-full bg-background/60">
							<HugeiconsIcon icon={Add01Icon} class="h-4 w-4" /> {t('own.auto.add')}
						</Button>
					{/snippet}
				</Popover.Trigger>
				<Popover.Content side="bottom" align="start" data-glass="menu" class="w-64 gap-0 p-2">
					{#each KINDS as kind (kind)}
						<button
							class="cursor-pointer rounded-xl px-3 py-2 text-left hover:bg-accent/20"
							onclick={() => add(kind)}>{t(`own.auto.${kind}`)}</button
						>
					{/each}
				</Popover.Content>
			</Popover.Root>
		</div>

		<div class="mb-4 mt-8 flex flex-wrap items-center gap-2">
			<h2 class="mr-auto text-xl font-bold" aria-live="polite">
				{list.ready ? t('own.auto.now', { songs: songsLine(list.total) }) : ''}
			</h2>
			{#if changed}
				<Button variant="outline" class="rounded-full bg-background/60" onclick={leave}>{t('common.cancel')}</Button>
				<Button class="rounded-full" disabled={saving || !rules.length} onclick={save}>
					{kept ? t('own.auto.save') : t('own.auto.create')}
				</Button>
			{:else}
				<Button class="gap-2 rounded-full" disabled={!list.total} onclick={() => list.play(0, false, title)}>
					<HugeiconsIcon icon={PlayIcon} class="h-4 w-4" /> {t('common.play_all')}
				</Button>
				<Button
					variant="outline"
					class="gap-2 rounded-full bg-background/60"
					disabled={!list.total}
					onclick={() => list.play(null, true, title)}
				>
					<HugeiconsIcon icon={ShuffleIcon} class="h-4 w-4" /> {t('common.shuffle')}
				</Button>
				<Button
					variant="outline"
					size="icon"
					class="rounded-full bg-background/60"
					aria-label={t('own.auto.delete')}
					title={t('own.auto.delete')}
					onclick={() => (deleting = true)}
				>
					<HugeiconsIcon icon={Delete02Icon} class="h-4 w-4" />
				</Button>
			{/if}
		</div>

		<div bind:clientWidth={width}>
			{#if list.failed}
				<ErrorState message={list.failed} onRetry={() => ownMusic[source].refresh()} />
			{:else if !list.ready}
				<div class="flex justify-center py-10"><AuraLoader class="h-8 w-8" /></div>
			{:else if !list.total}
				<p class="max-w-xl text-sm text-muted-foreground">{t('own.auto.none')}</p>
			{:else if width}
				<OwnWindow total={list.total} rowPx={56} under={CHROME} want={(a, b) => list.want(a, b)}>
					{#snippet row(i)}
						{@const line = list.at(i)}
						{#if typeof line === 'object' && 'song' in line}
							<OwnSongRow
								row={line.song}
								index={i}
								{table}
								onplay={(e) => press(i, line.song.song.video_id, e)}
							/>
						{:else}
							<div class="flex h-14 items-center px-2 text-xs tabular-nums text-muted-foreground" aria-hidden="true">
								{many(i + 1)}
							</div>
						{/if}
					{/snippet}
				</OwnWindow>
			{/if}
		</div>
	{/if}
</div>

<AlertDialog.Root bind:open={deleting}>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{t('own.auto.delete_title', { title: kept?.title ?? '' })}</AlertDialog.Title>
			<AlertDialog.Description>{t('own.auto.delete_desc')}</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{t('common.cancel')}</AlertDialog.Cancel>
			<AlertDialog.Action onclick={remove}>{t('own.auto.delete')}</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
