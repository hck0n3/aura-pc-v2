<script lang="ts">
	// "Correct details": what a file of the user's own says of itself. It is written into the file
	// (`own_edit.rs`), so every other player reads the same.
	import { open as pickFile } from '@tauri-apps/plugin-dialog';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Folder01Icon, ImageAdd02Icon } from '@hugeicons/core-free-icons';
	import * as Dialog from '$lib/components/ui/dialog';
	import { Button } from '$lib/components/ui/button';
	import { Input } from '$lib/components/ui/input';
	import * as api from '$lib/api';
	import type { OwnDetails } from '$lib/api';
	import { t, type TranslationKey } from '$lib/i18n.svelte';
	import { many } from '$lib/own.svelte';
	import { toast, ui } from '$lib/player.svelte';
	import { thumb } from '$lib/thumb';
	import CoverFallback from './CoverFallback.svelte';

	const FIELDS: { key: keyof OwnDetails; label: TranslationKey; half?: boolean; digits?: number }[] = [
		{ key: 'title', label: 'own.edit.song' },
		{ key: 'artist', label: 'own.edit.artist', half: true },
		{ key: 'albumArtist', label: 'own.edit.album_artist', half: true },
		{ key: 'album', label: 'own.edit.album' },
		{ key: 'year', label: 'own.edit.year', half: true, digits: 4 },
		{ key: 'genre', label: 'own.edit.genre', half: true },
		{ key: 'track', label: 'own.edit.track', half: true, digits: 4 },
		{ key: 'disc', label: 'own.edit.disc', half: true, digits: 3 }
	];
	const REFUSED: Record<string, TranslationKey> = {
		missing: 'own.edit.missing',
		format: 'own.edit.format',
		locked: 'own.edit.locked',
		disk: 'own.edit.disk',
		picture: 'own.edit.bad_picture'
	};
	const said = (e: unknown) => {
		const key = REFUSED[String(e)];
		return key ? t(key) : String(e);
	};

	let sheet = $state.raw<api.OwnSheet | null>(null);
	let draft = $state<OwnDetails | null>(null);
	/** A picture of this computer, to be its cover. */
	let picked = $state<string | null>(null);
	let saving = $state(false);
	const file = $derived(ui.details);

	$effect(() => {
		const path = file;
		sheet = draft = picked = null;
		if (!path) return;
		api.ownDetails(path)
			.then((s) => {
				if (path !== ui.details) return;
				sheet = s;
				draft = { ...s.details };
			})
			.catch((e) => {
				if (path !== ui.details) return;
				ui.details = null;
				toast.error(said(e));
			});
	});

	async function pickCover() {
		try {
			const path = await pickFile({
				multiple: false,
				title: t('own.edit.change_cover'),
				filters: [{ name: t('own.edit.pictures'), extensions: ['jpg', 'jpeg', 'png', 'webp'] }]
			});
			if (typeof path !== 'string') return;
			await api.ownPicture(path);
			picked = path;
		} catch (e) {
			toast.error(said(e));
		}
	}

	async function save() {
		if (!file || !draft || !sheet || saving) return;
		const before = sheet.details;
		const now = draft;
		if (!picked && FIELDS.every(({ key }) => now[key].trim() === before[key])) {
			ui.details = null;
			return;
		}
		saving = true;
		try {
			await api.ownCorrect(file, now, picked);
			ui.details = null;
			toast.success(t('own.edit.done'));
		} catch (e) {
			toast.error(said(e));
		} finally {
			saving = false;
		}
	}

	const cover = $derived(thumb(picked ?? sheet?.cover, 600));
</script>

<Dialog.Root bind:open={() => !!file && !!draft, (on) => !on && !saving && (ui.details = null)}>
	<Dialog.Content class="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-3xl">
		<Dialog.Header>
			<Dialog.Title>{t('own.edit.title')}</Dialog.Title>
			<Dialog.Description class="sr-only">{t('own.edit.hint')}</Dialog.Description>
		</Dialog.Header>
		{#if draft}
			<form
				class="flex flex-col gap-5"
				onsubmit={(e) => {
					e.preventDefault();
					save();
				}}
			>
				<div class="flex gap-6 max-sm:flex-col">
					<div class="flex w-56 shrink-0 flex-col items-center gap-3 max-sm:self-center">
						<div class="relative aspect-square w-full overflow-hidden rounded-2xl bg-muted">
							{#if cover}
								<img src={cover} alt="" class="h-full w-full object-cover" />
							{:else}
								<CoverFallback />
							{/if}
						</div>
						<Button type="button" variant="outline" size="sm" class="gap-1.5" onclick={pickCover}>
							<HugeiconsIcon icon={ImageAdd02Icon} class="h-4 w-4" />
							{t('own.edit.change_cover')}
						</Button>
						{#if picked && sheet && sheet.onAlbum > 1}
							<p class="text-center text-xs text-muted-foreground">
								{t('own.edit.whole_album', { count: many(sheet.onAlbum) })}
							</p>
						{/if}
					</div>
					<div class="grid min-w-0 flex-1 grid-cols-2 content-start gap-x-4 gap-y-3">
						{#each FIELDS as f (f.key)}
							<label class="flex min-w-0 flex-col gap-1 {f.half ? '' : 'col-span-2'}">
								<span class="px-1 text-xs text-muted-foreground">{t(f.label)}</span>
								<Input
									class="rounded-xl"
									bind:value={
										() => draft![f.key],
										(v) => (draft![f.key] = f.digits ? v.replace(/\D/g, '').slice(0, f.digits) : v)
									}
									inputmode={f.digits ? 'numeric' : undefined}
									spellcheck={false}
								/>
							</label>
						{/each}
					</div>
				</div>
				<div class="flex items-center justify-between gap-4 max-sm:flex-col max-sm:items-stretch">
					<span class="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
						<HugeiconsIcon icon={Folder01Icon} class="h-4 w-4 shrink-0" />
						<span class="min-w-0 select-text [overflow-wrap:anywhere]">{file}</span>
					</span>
					<div class="flex shrink-0 justify-end gap-2">
						<Button type="button" variant="outline" disabled={saving} onclick={() => (ui.details = null)}>
							{t('common.cancel')}
						</Button>
						<Button type="submit" disabled={saving || !draft.title.trim()}>
							{saving ? t('own.edit.saving') : t('common.save')}
						</Button>
					</div>
				</div>
			</form>
		{/if}
	</Dialog.Content>
</Dialog.Root>
