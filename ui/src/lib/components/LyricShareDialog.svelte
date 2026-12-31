<!-- "Share lyrics": pick a few lines, and send them as text or as a picture (lyricimage.ts). As in
     Aura for Android. Mounted once in the layout, opened from the lyrics. -->
<script lang="ts">
	import { untrack } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		Copy01Icon,
		Image01Icon,
		ImageDownload02Icon,
		Tick02Icon
	} from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import * as Dialog from '$lib/components/ui/dialog';
	import { Button } from '$lib/components/ui/button';
	import { copyText } from '$lib/clipboard';
	import { drawLyricCard, GROUNDS, type Ground } from '$lib/lyricimage';
	import { MAX_LINES, shareText, toggleLine } from '$lib/lyricshare';
	import { prefs, toast, ui } from '$lib/player.svelte';
	import { shareLink } from '$lib/sharelinks';
	import { t } from '$lib/i18n.svelte';

	let picked = $state<number[]>([]);
	let ground = $state<Ground>('solid');
	let busy = $state(false);
	let list = $state<HTMLElement>();
	/** The picture as it will be sent. */
	let preview = $state('');

	// Kept while the window fades out, so it doesn't empty itself on the way.
	let shown = $state.raw(ui.lyricShare);
	$effect(() => {
		const share = ui.lyricShare;
		if (!share) return;
		shown = share;
		untrack(() => (picked = [share.at]));
	});
	$effect(() => {
		list?.querySelector('[aria-pressed=true]')?.scrollIntoView({ block: 'center' });
	});

	const lines = $derived(picked.flatMap((i) => shown?.lines[i] ?? []));
	const card = $derived(
		shown && {
			lines,
			title: shown.song.title,
			artists: shown.song.artists,
			cover: shown.song.thumbnail
		}
	);

	$effect(() => {
		if (!ui.lyricShare || !card?.lines.length) return;
		let gone = false;
		drawLyricCard(card, ground).then(
			(png) => {
				if (gone) return;
				URL.revokeObjectURL(preview);
				preview = URL.createObjectURL(png);
			},
			() => {}
		);
		return () => (gone = true);
	});

	function pick(i: number) {
		const next = toggleLine(picked, i);
		if (next) picked = next;
		else toast(t('lyrics.share_full', { count: MAX_LINES }));
	}

	async function run(how: 'text' | 'copy' | 'save') {
		if (!shown || !card || busy) return;
		busy = true;
		const { song } = shown;
		try {
			if (how === 'text') {
				// A file of the user's has no link, and its id is where it is on their disk.
				const link = api.isLocalId(song.videoId)
					? null
					: shareLink({ kind: 'song', id: song.videoId }, prefs.songLink);
				await copyText(shareText(lines, song.title, song.artists, link));
				toast.success(t('lyrics.share_text_done'));
				return;
			}
			const png = new Uint8Array(await (await drawLyricCard(card, ground)).arrayBuffer());
			if (how === 'copy') {
				await api.copyRecapCard(png);
				toast.success(t('wrapped.image_copied'));
			} else if (await api.saveRecapCard(png, `${song.title.replace(/[\\/:*?"<>|]/g, ' ')}.png`)) {
				toast.success(t('wrapped.image_saved'));
			}
		} catch {
			toast.error(t(how === 'text' ? 'toasts.could_not_copy_link' : 'wrapped.image_failed'));
		} finally {
			busy = false;
		}
	}
</script>

<Dialog.Root bind:open={() => !!ui.lyricShare, (o) => !o && (ui.lyricShare = null)}>
	<Dialog.Content class="sm:max-w-3xl">
		<Dialog.Header>
			<Dialog.Title>{t('lyrics.share')}</Dialog.Title>
			<Dialog.Description>{t('lyrics.share_hint', { count: MAX_LINES })}</Dialog.Description>
		</Dialog.Header>

		<div class="grid min-h-0 gap-5 sm:grid-cols-[1fr_18rem]">
			<div bind:this={list} class="flex max-h-[min(26rem,50vh)] flex-col gap-1 overflow-y-auto p-1">
				{#each shown?.lines ?? [] as line, i (i)}
					{@const on = picked.includes(i)}
					<button
						type="button"
						aria-pressed={on}
						class="flex shrink-0 cursor-pointer items-start gap-3 rounded-lg px-3 py-2 text-left text-sm transition-colors {on
							? 'bg-primary/15 font-semibold'
							: 'text-muted-foreground hover:bg-foreground/5 hover:text-foreground'}"
						onclick={() => pick(i)}
					>
						<span class="min-w-0 flex-1 wrap-anywhere">{line}</span>
						{#if on}<HugeiconsIcon icon={Tick02Icon} class="mt-0.5 size-4 shrink-0 text-primary" />{/if}
					</button>
				{/each}
			</div>
			<div class="flex flex-col items-center gap-3">
				{#if preview && lines.length}
					<img src={preview} alt={t('lyrics.share_preview')} class="max-h-[min(20rem,42vh)] rounded-xl" />
				{:else}
					<div class="aspect-[4/5] h-[min(20rem,42vh)] rounded-xl bg-muted/40"></div>
				{/if}
				<div class="flex rounded-full border p-0.5" role="group" aria-label={t('lyrics.share_ground')}>
					{#each GROUNDS as g (g)}
						<button
							type="button"
							aria-pressed={ground === g}
							class="cursor-pointer rounded-full px-3 py-1 text-xs font-medium transition-colors {ground === g
								? 'bg-primary text-primary-foreground'
								: 'text-muted-foreground hover:text-foreground'}"
							onclick={() => (ground = g)}
						>
							{t(`lyrics.share_${g}`)}
						</button>
					{/each}
				</div>
			</div>
		</div>

		<Dialog.Footer>
			<Button variant="outline" disabled={busy || !lines.length} onclick={() => run('text')}>
				<HugeiconsIcon icon={Copy01Icon} />
				{t('lyrics.share_text')}
			</Button>
			<Button variant="outline" disabled={busy || !lines.length} onclick={() => run('copy')}>
				<HugeiconsIcon icon={Image01Icon} />
				{t('wrapped.copy_image')}
			</Button>
			<Button disabled={busy || !lines.length} onclick={() => run('save')}>
				<HugeiconsIcon icon={ImageDownload02Icon} />
				{t('wrapped.save_image')}
			</Button>
		</Dialog.Footer>
	</Dialog.Content>
</Dialog.Root>
