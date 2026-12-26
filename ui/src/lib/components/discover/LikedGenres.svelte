<script lang="ts">
	import { fitName } from '$lib/fittitle.svelte';
	// "What music do you like?": a start for the recommendations before there is any history. The
	// genres count from the moment they are picked; the artists of those genres can be followed.
	import { onMount } from 'svelte';
	import { SvelteSet } from 'svelte/reactivity';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { FavouriteIcon, Tick02Icon } from '@hugeicons/core-free-icons';
	import SectionHeading from '$lib/components/SectionHeading.svelte';
	import { Button } from '$lib/components/ui/button';
	import * as api from '$lib/api';
	import { addToLibrary, followSavedArtists, inLibrary, toast } from '$lib/player.svelte';
	import { thumb } from '$lib/thumb';
	import { t, type TranslationKey } from '$lib/i18n.svelte';

	let { onchange }: { onchange?: () => void } = $props();

	let offered = $state.raw<string[]>([]);
	const picked = new SvelteSet<string>();
	let artists = $state.raw<api.BrowseItem[]>([]);
	const chosen = new SvelteSet<string>();
	let following = $state(false);
	const name = (id: string) => t(`discover.genres.${id}` as TranslationKey);

	onMount(() => {
		api.likedGenres()
			.then((g) => {
				offered = g.offered;
				for (const id of g.picked) picked.add(id);
				if (picked.size) return look();
			})
			.catch((e) => toast.error(String(e)));
		return () => clearTimeout(waiting);
	});

	let waiting: ReturnType<typeof setTimeout> | undefined;
	let asked = 0;
	async function look() {
		const mine = ++asked;
		const found = picked.size ? await api.artistsOfGenres([...picked]).catch(() => null) : [];
		if (mine !== asked) return;
		if (!found) toast.error(t('discover.liked.failed'));
		else artists = found.filter((a) => !inLibrary(a));
	}

	function toggle(id: string) {
		if (!picked.delete(id)) picked.add(id);
		api.setLikedGenres([...picked]).catch((e) => toast.error(String(e)));
		// Someone picking several is not done yet: one search for them all.
		clearTimeout(waiting);
		waiting = setTimeout(look, 900);
	}

	async function follow() {
		if (following) return;
		following = true;
		const mine = artists.filter((a) => chosen.has(a.id));
		try {
			await api.followForTaste(mine.map((a) => [a.id, a.title]));
			// One after another: signed in, each is a write on the account.
			for (const artist of mine) await addToLibrary(artist);
			await followSavedArtists();
			toast.success(t('discover.liked.done'));
			artists = artists.filter((a) => !chosen.has(a.id));
			chosen.clear();
			onchange?.();
		} catch (e) {
			toast.error(String(e));
		} finally {
			following = false;
		}
	}
</script>

<section>
	<SectionHeading title={t('discover.liked.title')} icon={FavouriteIcon} />
	<p class="mb-4 max-w-2xl text-sm text-muted-foreground">{t('discover.liked.hint')}</p>
	<div class="flex flex-wrap gap-2">
		{#each offered as id (id)}
			{@const on = picked.has(id)}
			<button
				aria-pressed={on}
				onclick={() => toggle(id)}
				class="cursor-pointer rounded-full border px-4 py-1.5 text-sm font-medium {on
					? 'border-primary bg-primary text-primary-foreground'
					: 'hover:border-primary/60 hover:bg-muted'}"
			>
				{name(id)}
			</button>
		{/each}
	</div>
	{#if artists.length}
		<div class="mt-6 mb-3 flex h-8 items-center justify-between gap-4">
			<h3 class="font-heading text-base font-bold">{t('discover.liked.artists')}</h3>
			{#if chosen.size}
				<Button size="sm" disabled={following} onclick={follow}>
					{t('discover.liked.follow', { count: chosen.size })}
				</Button>
			{/if}
		</div>
		<div class="grid grid-cols-[repeat(auto-fill,minmax(7.5rem,1fr))] gap-3">
			{#each artists as artist (artist.id)}
				{@const on = chosen.has(artist.id)}
				<button
					aria-pressed={on}
					onclick={() => (chosen.delete(artist.id) ? undefined : chosen.add(artist.id))}
					class="cursor-pointer rounded-xl p-2 text-center hover:bg-muted"
				>
					<span class="relative mx-auto block h-24 w-24">
						<img
							src={thumb(artist.thumbnail, 200)}
							alt=""
							class="h-full w-full rounded-full bg-muted object-cover {on
								? 'ring-2 ring-primary ring-offset-2 ring-offset-background'
								: ''}"
						/>
						{#if on}
							<span
								class="absolute right-0 bottom-0 grid h-7 w-7 place-items-center rounded-full bg-primary text-primary-foreground"
							>
								<HugeiconsIcon icon={Tick02Icon} strokeWidth={2.5} class="h-4 w-4" />
							</span>
						{/if}
					</span>
					<span class="mt-2 block text-sm font-medium [overflow-wrap:anywhere]" {@attach fitName(artist.title)}>{artist.title}</span>
				</button>
			{/each}
		</div>
	{/if}
</section>
