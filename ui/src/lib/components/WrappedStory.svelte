<script lang="ts">
	// The recap as a story: one card at a time over the whole window. Click the right side to go on
	// and the left to go back, or use the arrow keys. Every card can be saved or copied as a picture.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		ArrowLeft01Icon,
		ArrowRight01Icon,
		Copy01Icon,
		Image01Icon
	} from '@hugeicons/core-free-icons';
	import { Image } from '@tauri-apps/api/image';
	import { writeImage } from '@tauri-apps/plugin-clipboard-manager';
	import { save } from '@tauri-apps/plugin-dialog';
	import { Button } from '$lib/components/ui/button';
	import * as Dialog from '$lib/components/ui/dialog';
	import * as api from '$lib/api';
	import { t } from '$lib/i18n.svelte';
	import { toast } from '$lib/player.svelte';
	import { thumb } from '$lib/thumb';
	import type { Period } from '$lib/wrapped';
	import { drawCard } from '$lib/wrappedimage';
	import { imageName, type CardView } from '$lib/wrappedview';

	let {
		open = $bindable(false),
		cards,
		period
	}: { open?: boolean; cards: CardView[]; period: Period } = $props();

	let at = $state(0);
	$effect(() => {
		if (open) at = 0;
	});
	const card = $derived(cards[Math.min(at, cards.length - 1)]);
	const back = () => (at = Math.max(0, at - 1));
	const next = () => {
		if (at < cards.length - 1) at++;
		else open = false;
	};

	function onkeydown(e: KeyboardEvent) {
		if (e.key === 'ArrowRight') next();
		else if (e.key === 'ArrowLeft') back();
		else return;
		// The app's own arrows move the song.
		e.preventDefault();
		e.stopPropagation();
	}

	let failed = $state<Record<string, boolean>>({});
	let busy = $state(false);

	async function share(how: 'save' | 'copy') {
		busy = true;
		try {
			const bytes = new Uint8Array(await (await drawCard(card)).arrayBuffer());
			if (how === 'copy') {
				await writeImage(await Image.fromBytes(bytes));
				toast.success(t('wrapped.image_copied'));
				return;
			}
			const path = await save({
				defaultPath: imageName(period, at),
				filters: [{ name: 'PNG', extensions: ['png'] }]
			});
			if (!path) return;
			let raw = '';
			for (let i = 0; i < bytes.length; i += 0x8000)
				raw += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
			await api.wrappedSaveImage(path, btoa(raw));
			toast.success(t('wrapped.image_saved'));
		} catch {
			toast.error(t('wrapped.image_failed'));
		} finally {
			busy = false;
		}
	}
</script>

{#snippet art(url: string | null | undefined, cls: string, px: number)}
	<div class="shrink-0 overflow-hidden bg-foreground/[0.06] {card.round ? 'rounded-full' : 'rounded-xl'} {cls}">
		{#if url && !failed[url]}
			<img
				src={thumb(url, px)}
				alt=""
				class="h-full w-full object-cover"
				draggable="false"
				onerror={() => (failed = { ...failed, [url]: true })}
			/>
		{/if}
	</div>
{/snippet}

<Dialog.Root bind:open>
	<Dialog.Content
		class="flex h-[min(92vh,56rem)] w-[min(92vw,34rem)] max-w-none flex-col gap-4 overflow-hidden bg-background p-6 sm:max-w-none"
		{onkeydown}
	>
		<div
			class="pointer-events-none absolute inset-0 -z-10 opacity-30"
			style="background:radial-gradient(90% 70% at 90% 0%, var(--primary) 0%, transparent 70%)"
		></div>
		<div class="flex gap-1 pr-10" aria-hidden="true">
			{#each cards as _, i (i)}
				<span class="h-1 flex-1 rounded-full {i <= at ? 'bg-primary' : 'bg-foreground/15'}"></span>
			{/each}
		</div>
		{#if card}
			<Dialog.Title class="text-sm font-semibold text-primary">{card.kicker}</Dialog.Title>
			<!-- Two buttons under the text, a third and two thirds wide, so a click anywhere turns the
			     card and a keyboard or a screen reader still finds both. -->
			<div class="relative min-h-0 flex-1">
				<button
					class="absolute inset-y-0 left-0 w-1/3 cursor-pointer"
					aria-label={t('wrapped.previous')}
					onclick={back}
				></button>
				<button
					class="absolute inset-y-0 right-0 w-2/3 cursor-pointer"
					aria-label={t('wrapped.next')}
					onclick={next}
				></button>
				{#key at}
					<div
						class="content-in pointer-events-none flex h-full flex-col justify-center gap-4 overflow-hidden"
						aria-live="polite"
					>
						{#if card.cover && !card.list}{@render art(card.cover, 'h-56 w-56', 544)}{/if}
						{#if card.big}
							<p class="line-clamp-3 font-heading text-5xl font-bold tracking-tight [overflow-wrap:anywhere]">
								{card.big}
							</p>
						{/if}
						{#each card.lines as line, i (i)}
							<p class="text-base text-muted-foreground">{line}</p>
						{/each}
						{#if card.bars}
							<div class="flex h-28 items-end gap-1" aria-hidden="true">
								{#each card.bars as b, i (i)}
									<span
										class="flex-1 rounded-sm bg-primary"
										style="height:{Math.max(2, b * 100)}%"
									></span>
								{/each}
							</div>
						{/if}
						{#if card.stats}
							<dl class="grid grid-cols-2 gap-4">
								{#each card.stats as s (s.label)}
									<div class="flex flex-col-reverse">
										<dt class="text-sm text-muted-foreground">{s.label}</dt>
										<dd class="font-heading text-3xl font-bold tabular-nums">{s.value}</dd>
									</div>
								{/each}
							</dl>
						{/if}
						{#if card.list}
							<ol class="flex flex-col gap-3">
								{#each card.list as l, i (i)}
									<li class="flex items-center gap-4">
										{@render art(l.cover, 'h-16 w-16', 226)}
										<div class="min-w-0">
											<div class="truncate font-heading text-lg font-semibold">{l.title}</div>
											<div class="truncate text-sm text-muted-foreground">{l.detail}</div>
										</div>
									</li>
								{/each}
							</ol>
						{/if}
					</div>
				{/key}
			</div>
			<div class="flex items-center justify-between gap-2">
				<div class="flex gap-2">
					<Button variant="outline" size="sm" class="gap-2" disabled={busy} onclick={() => share('save')}>
						<HugeiconsIcon icon={Image01Icon} class="h-4 w-4" /> {t('wrapped.save_image')}
					</Button>
					<Button variant="ghost" size="sm" class="gap-2" disabled={busy} onclick={() => share('copy')}>
						<HugeiconsIcon icon={Copy01Icon} class="h-4 w-4" /> {t('wrapped.copy_image')}
					</Button>
				</div>
				<div class="flex items-center gap-1">
					<Button variant="ghost" size="icon-sm" disabled={!at} aria-label={t('wrapped.previous')} onclick={back}>
						<HugeiconsIcon icon={ArrowLeft01Icon} class="h-4 w-4" />
					</Button>
					<span class="sr-only" aria-live="polite">
						{t('wrapped.progress', { n: at + 1, total: cards.length })}
					</span>
					<Button variant="ghost" size="icon-sm" aria-label={t('wrapped.next')} onclick={next}>
						<HugeiconsIcon icon={ArrowRight01Icon} class="h-4 w-4" />
					</Button>
				</div>
			</div>
			<p class="text-xs text-muted-foreground/70">{t('wrapped.share_note')}</p>
		{/if}
	</Dialog.Content>
</Dialog.Root>
