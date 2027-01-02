<script lang="ts">
	// On a home Aura knows nothing about yet: a way to say what music you like. Closed, it is gone
	// for good; the same choice stays in Discover, under Your taste.
	import { onMount } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { FavouriteIcon } from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import * as api from '$lib/api';
	import { t } from '$lib/i18n.svelte';

	const CLOSED = 'taste_invite_closed';
	let shown = $state(false);

	onMount(() => {
		try {
			if (localStorage.getItem(CLOSED)) return;
		} catch {
			return;
		}
		Promise.all([api.likedGenres(), api.myTaste()])
			.then(([genres, taste]) => (shown = !genres.picked.length && !taste.artists.length))
			.catch(() => {});
	});

	function close() {
		shown = false;
		try {
			localStorage.setItem(CLOSED, '1');
		} catch {
			// Not stored: it still holds for this visit.
		}
	}
</script>

{#if shown}
	<section class="flex flex-wrap items-center gap-4 rounded-2xl bg-card/60 p-4">
		<span
			class="grid h-11 w-11 shrink-0 place-items-center rounded-full bg-primary/15 text-primary"
		>
			<HugeiconsIcon icon={FavouriteIcon} class="h-5 w-5" />
		</span>
		<div class="min-w-0 flex-1 basis-64">
			<h2 class="font-heading text-lg font-bold">{t('discover.liked.home_title')}</h2>
			<p class="text-sm text-muted-foreground">{t('discover.liked.home_note')}</p>
		</div>
		<Button variant="ghost" size="sm" onclick={close}>{t('discover.liked.home_later')}</Button>
		<Button size="sm" href="/discover?tab=taste">{t('discover.liked.home_go')}</Button>
	</section>
{/if}
