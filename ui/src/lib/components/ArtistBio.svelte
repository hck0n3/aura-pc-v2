<script lang="ts">
	// Who the artist is: YouTube Music's own words, else what Wikipedia, Apple Music or Spotify say
	// with their name under it, else a sentence made from the page. In the app's language, with the
	// original a click away.
	import * as api from '$lib/api';
	import type { ArtistBio, SongItem } from '$lib/api';
	import SectionHeading from './SectionHeading.svelte';
	import { currentLocale, t } from '$lib/i18n.svelte';

	let {
		name,
		own: said,
		bio,
		settled,
		songs
	}: {
		name?: string;
		/** YouTube Music's description. */
		own?: string;
		bio?: ArtistBio | null;
		/** Every source was asked, so there is nothing left to wait for. */
		settled: boolean;
		songs: SongItem[];
	} = $props();

	/** A blank one is none. */
	const own = $derived(said?.trim());
	const text = $derived(own || bio?.text);
	const generated = $derived.by(() => {
		if (text || !settled || !name) return '';
		const titles = songs.filter((s) => !s.is_video).slice(0, 3);
		return titles.length
			? t('artist.about_songs', { name, songs: titles.map((s) => `“${s.title}”`).join(', ') })
			: t('artist.about', { name });
	});

	let expanded = $state(false);
	let original = $state(false);
	let translated = $state<{ text: string; from: string } | null>(null);
	$effect(() => {
		const wanted = text;
		const language = currentLocale.id;
		translated = null;
		original = false;
		expanded = false;
		if (!wanted) return;
		let on = true;
		// Untranslated is a fine way to show it, so a failure says nothing.
		api
			.translateAbout(wanted, language, own ? undefined : bio?.language)
			.then((r) => {
				if (on) translated = r;
			})
			.catch(() => {});
		return () => {
			on = false;
		};
	});

	const shown = $derived((translated && !original ? translated.text : text) || generated);
	const from = $derived.by(() => {
		if (!translated?.from) return '';
		try {
			const names = new Intl.DisplayNames([currentLocale.id.replace('_', '-')], { type: 'language' });
			return names.of(translated.from) ?? translated.from;
		} catch {
			return translated.from;
		}
	});
	const SOURCES = { wikipedia: 'Wikipedia (CC BY-SA)', apple: 'Apple Music', spotify: 'Spotify' };
	const small = 'cursor-pointer text-xs font-semibold text-muted-foreground hover:text-foreground';
</script>

{#if shown}
	<section>
		<SectionHeading title={t('artist.about_title')} />
		<p
			class="max-w-4xl text-base leading-relaxed text-foreground/80 {expanded
				? 'whitespace-pre-line'
				: 'line-clamp-4'}"
		>
			{shown}
		</p>
		{#if text}
			<div class="mt-2 flex flex-wrap items-baseline gap-x-3 gap-y-1 text-xs text-muted-foreground">
				<button class="{small} uppercase" onclick={() => (expanded = !expanded)}>
					{expanded ? t('common.less') : t('common.more')}
				</button>
				{#if !own && bio}
					<span>{t('artist.bio_source', { source: SOURCES[bio.source] })}</span>
				{/if}
				{#if translated}
					{#if !original && from}<span>{t('artist.translated_from', { language: from })}</span>{/if}
					<button class={small} onclick={() => (original = !original)}>
						{original ? t('artist.show_translation') : t('artist.show_original')}
					</button>
				{/if}
			</div>
		{/if}
	</section>
{/if}
