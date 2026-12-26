<script lang="ts">
	import { onMount, untrack } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		FavouriteIcon,
		GlobeIcon,
		HistoryIcon,
		RadioIcon,
		Search01Icon
	} from '@hugeicons/core-free-icons';
	import ErrorState from '$lib/components/ErrorState.svelte';
	import SectionHeading from '$lib/components/SectionHeading.svelte';
	import StationRow from './StationRow.svelte';
	import TrackRowSkeleton from '$lib/components/TrackRowSkeleton.svelte';
	import { Button } from '$lib/components/ui/button';
	import { Input } from '$lib/components/ui/input';
	import * as api from '$lib/api';
	import type { Station, StationCategory } from '$lib/api';
	import { openPlayer, toast } from '$lib/player.svelte';
	import { currentLocale, t } from '$lib/i18n.svelte';

	const CATEGORIES = ['popular', 'music', 'rock', 'jazz', 'news', 'worldwide'] as const;
	const SEARCH_WAIT_MS = 450;
	/** Rows on the page at most, however far it is scrolled. */
	const MOST = 256;

	let kept = $state.raw<api.KeptStations>({ favorites: [], recent: [] });
	let category = $state<StationCategory>('popular');
	let country = $state<string | null>(null);
	let countries = $state.raw<string[] | null>(null);
	let countryQuery = $state('');
	let typed = $state('');
	let query = $state('');

	let stations = $state.raw<Station[]>([]);
	let next = $state<number | null>(null);
	let loading = $state(false);
	let failed = $state(false);
	// Bumped by every new list: an answer for the one before it is dropped.
	let turn = 0;

	const searching = $derived(query.length >= 2);
	const pickingCountry = $derived(!searching && category === 'worldwide' && !country);
	const favorites = $derived(new Set(kept.favorites.map((s) => s.id)));

	const names = $derived(new Intl.DisplayNames([currentLocale.id.replace('_', '-')], { type: 'region' }));
	function nameOf(code: string): string {
		try {
			return names.of(code) ?? code;
		} catch {
			return code; // not a country code Intl accepts
		}
	}
	const plain = (s: string) => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();
	const shownCountries = $derived(
		(countries ?? [])
			.map((code) => ({ code, name: nameOf(code) }))
			.filter((c) => plain(c.name).includes(plain(countryQuery.trim())))
	);

	onMount(() => {
		api.keptStations()
			.then((k) => (kept = k))
			.catch(() => {});
	});

	$effect(() => {
		const said = typed.trim();
		const timer = setTimeout(() => (query = said), said ? SEARCH_WAIT_MS : 0);
		return () => clearTimeout(timer);
	});

	const ask = (offset: number) =>
		searching
			? api.searchStations(query, offset)
			: api.browseStations(category, country, currentLocale.id, offset);

	async function load(more = false) {
		const mine = more ? turn : ++turn;
		if (!more) {
			stations = [];
			next = null;
		}
		loading = true;
		failed = false;
		try {
			const page = await ask(more ? next! : 0);
			if (mine !== turn) return;
			const seen = new Set(stations.map((s) => s.id));
			stations = [...stations, ...page.stations.filter((s) => !seen.has(s.id))].slice(0, MOST);
			next = stations.length < MOST ? (page.next ?? null) : null;
		} catch {
			if (mine === turn) failed = true;
		} finally {
			if (mine === turn) loading = false;
		}
	}
	async function loadCountries() {
		if (countries) return;
		failed = false;
		countries = await api.stationCountries().catch(() => null);
		failed = !countries;
	}
	$effect(() => {
		void [query, category, country, currentLocale.id];
		const picking = pickingCountry;
		untrack(() => {
			if (!picking) return load();
			turn++;
			loading = false;
			loadCountries();
		});
	});

	function sentinel(node: HTMLElement) {
		const io = new IntersectionObserver(
			([e]) => e.isIntersecting && !loading && !failed && next !== null && load(true),
			{ rootMargin: '600px 0px' }
		);
		io.observe(node);
		return () => io.disconnect();
	}

	async function play(station: Station) {
		openPlayer();
		try {
			kept = await api.playStation(station);
		} catch (e) {
			toast.error(String(e));
		}
	}
	async function favorite(station: Station) {
		try {
			kept = await api.favoriteStation(station, !favorites.has(station.id));
		} catch (e) {
			toast.error(String(e));
		}
	}
</script>

{#snippet list(rows: Station[])}
	<div class="grid gap-1 lg:grid-cols-2">
		{#each rows as station (station.id)}
			<StationRow
				{station}
				country={nameOf(station.country)}
				favorite={favorites.has(station.id)}
				onplay={() => play(station)}
				onfavorite={() => favorite(station)}
			/>
		{/each}
	</div>
{/snippet}

<div class="mb-4 flex flex-wrap items-center gap-3">
	<p class="min-w-0 flex-1 text-sm text-muted-foreground">{t('discover.radio.subtitle')}</p>
	<div class="relative w-full sm:w-64">
		<HugeiconsIcon
			icon={Search01Icon}
			class="pointer-events-none absolute top-1/2 left-3 h-4 w-4 -translate-y-1/2 text-muted-foreground"
		/>
		<Input
			bind:value={typed}
			class="pl-9"
			placeholder={t('discover.radio.search')}
			aria-label={t('discover.radio.search')}
		/>
	</div>
</div>
<div class="mb-6 flex flex-wrap gap-2">
	{#each CATEGORIES as c (c)}
		<Button
			variant={!searching && category === c ? 'default' : 'outline'}
			size="sm"
			class="rounded-full"
			aria-pressed={!searching && category === c}
			onclick={() => {
				typed = '';
				query = '';
				country = null;
				category = c;
			}}
		>
			{t(`discover.radio.${c}`)}
		</Button>
	{/each}
</div>

{#if !searching && category === 'popular'}
	{#if kept.favorites.length}
		<section class="mb-8">
			<SectionHeading title={t('discover.radio.favorites')} icon={FavouriteIcon} />
			{@render list(kept.favorites)}
		</section>
	{/if}
	{#if kept.recent.length}
		<section class="mb-8">
			<SectionHeading title={t('discover.radio.recent')} icon={HistoryIcon} />
			{@render list(kept.recent.slice(0, 6))}
		</section>
	{/if}
{/if}

{#if pickingCountry}
	<SectionHeading title={t('discover.radio.pick_country')} icon={GlobeIcon}>
		<Input
			bind:value={countryQuery}
			class="ml-auto w-56"
			placeholder={t('discover.radio.search_countries')}
			aria-label={t('discover.radio.search_countries')}
		/>
	</SectionHeading>
	{#if failed}
		<ErrorState message={t('discover.radio.error')} onRetry={loadCountries} />
	{:else if countries}
		<div class="grid grid-cols-[repeat(auto-fill,minmax(11rem,1fr))] gap-2">
			{#each shownCountries as c (c.code)}
				<button
					class="cursor-pointer [overflow-wrap:anywhere] rounded-xl border bg-card/40 px-3 py-2.5 text-left text-sm font-medium transition hover:bg-accent/10"
					onclick={() => (country = c.code)}
				>
					{c.name}
				</button>
			{/each}
		</div>
		{#if !shownCountries.length}
			<p class="text-sm text-muted-foreground">{t('common.no_matches')}</p>
		{/if}
	{:else}
		<p class="text-sm text-muted-foreground">{t('common.loading')}</p>
	{/if}
{:else}
	<SectionHeading
		title={!searching && country
			? t('discover.radio.stations_of', { country: nameOf(country) })
			: t('discover.radio.stations')}
		icon={RadioIcon}
	>
		{#if !searching && country}
			<Button variant="ghost" size="sm" class="ml-auto" onclick={() => (country = null)}>
				{t('discover.radio.change_country')}
			</Button>
		{/if}
	</SectionHeading>
	{@render list(stations)}
	{#if loading}
		{#each Array(stations.length ? 2 : 8) as _, i (i)}<TrackRowSkeleton />{/each}
	{:else if failed}
		<ErrorState
			message={t('discover.radio.error')}
			onRetry={() => load(stations.length > 0 && next !== null)}
		/>
	{:else if !stations.length}
		<p class="text-sm text-muted-foreground">{t('discover.radio.none')}</p>
	{/if}
	<!-- Keyed on the page, so one that still leaves the end in view asks for the next. -->
	{#key next}
		{#if next !== null}<div {@attach sentinel}></div>{/if}
	{/key}
{/if}
