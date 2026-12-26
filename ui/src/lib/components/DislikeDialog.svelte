<script lang="ts">
	// What the dislike button asks: only this song, or the artist for good. Hiding an artist takes
	// likes, saved albums and the follow with it, so that one is asked once more, with the count.
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { ThumbsDownIcon, UserBlock01Icon } from '@hugeicons/core-free-icons';
	import * as Dialog from '$lib/components/ui/dialog';
	import { Button } from '$lib/components/ui/button';
	import { artistOf, askHideArtist, asking, hideArtist, rateAs } from '$lib/hidden.svelte';
	import { t } from '$lib/i18n.svelte';

	const artist = $derived(asking.song && artistOf(asking.song));

	function dislike() {
		const song = asking.song;
		asking.song = null;
		if (song) void rateAs(song, 'dislike');
	}

	function notInterested() {
		const who = artist;
		asking.song = null;
		if (who) void askHideArtist(who);
	}

	function confirm() {
		const who = asking.artist;
		asking.artist = null;
		if (who) void hideArtist({ id: who.id, name: who.name });
	}
</script>

{#snippet choice(icon: typeof ThumbsDownIcon, title: string, desc: string, onclick: () => void)}
	<button
		class="flex w-full cursor-pointer items-start gap-3 rounded-lg border p-3 text-left transition hover:bg-accent/10 focus-visible:ring-2 focus-visible:ring-ring"
		{onclick}
	>
		<HugeiconsIcon {icon} class="mt-0.5 h-5 w-5 shrink-0" />
		<span class="min-w-0">
			<span class="block text-sm font-medium">{title}</span>
			<span class="mt-0.5 block text-xs leading-relaxed text-muted-foreground">{desc}</span>
		</span>
	</button>
{/snippet}

<Dialog.Root bind:open={() => !!asking.song, (open) => !open && (asking.song = null)}>
	<Dialog.Content class="sm:max-w-md">
		<Dialog.Header>
			<Dialog.Title>{t('hidden.choice_title')}</Dialog.Title>
			<Dialog.Description class="wrap-anywhere">{asking.song?.title ?? ''}</Dialog.Description>
		</Dialog.Header>
		<div class="flex flex-col gap-2">
			{@render choice(ThumbsDownIcon, t('common.dislike'), t('hidden.choice_song'), dislike)}
			{#if artist}
				{@render choice(
					UserBlock01Icon,
					t('hidden.not_interested'),
					t('hidden.choice_artist', { artist: artist.name }),
					notInterested
				)}
			{/if}
		</div>
	</Dialog.Content>
</Dialog.Root>

<Dialog.Root bind:open={() => !!asking.artist, (open) => !open && (asking.artist = null)}>
	<Dialog.Content class="sm:max-w-md">
		<Dialog.Header>
			<Dialog.Title>{t('hidden.not_interested')}</Dialog.Title>
			<Dialog.Description>
				{t('hidden.artist_desc')}
				{t(asking.artist?.likes === 1 ? 'hidden.artist_takes_one' : 'hidden.artist_takes', {
					count: asking.artist?.likes ?? 0,
					artist: asking.artist?.name ?? ''
				})}
			</Dialog.Description>
		</Dialog.Header>
		<Dialog.Footer>
			<Button variant="ghost" onclick={() => (asking.artist = null)}>{t('common.cancel')}</Button>
			<Button onclick={confirm}>{t('hidden.not_interested')}</Button>
		</Dialog.Footer>
	</Dialog.Content>
</Dialog.Root>
