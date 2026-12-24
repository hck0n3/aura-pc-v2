// What the podcast screens share and that needs no app running: ids, links, the categories and the
// countries of Apple's charts, and which episodes were left half heard. Checked by podcasts.check.ts.

/** What stands where a song has its artist's channel: the show, by its feed (`SHOW_PREFIX`). */
export const PODCAST_PREFIX = 'PODCAST:';
export const isPodcastId = (id: string | undefined | null): boolean =>
	!!id && id.startsWith(PODCAST_PREFIX);
/** An episode's song id is the address of its audio (`is_url_id` in podcast.rs). */
export const isEpisodeId = (id: string | undefined | null): boolean =>
	!!id && /^https?:\/\//i.test(id);

export const podcastHref = (feedUrl: string): string =>
	`/podcasts?feed=${encodeURIComponent(feedUrl)}`;
/** The page behind an artist link: the show's, for an episode. */
export const artistHref = (id: string): string =>
	isPodcastId(id)
		? podcastHref(id.slice(PODCAST_PREFIX.length))
		: `/artist/${encodeURIComponent(id)}`;

/** Apple's genres, the ones Aura on Android shows and in its order. */
export const CATEGORIES = [
	{ genre: 1303, key: 'comedy' },
	{ genre: 1489, key: 'news' },
	{ genre: 1324, key: 'society' },
	{ genre: 1321, key: 'business' },
	{ genre: 1304, key: 'education' },
	{ genre: 1318, key: 'technology' },
	{ genre: 1545, key: 'sports' },
	{ genre: 1512, key: 'health' },
	{ genre: 1488, key: 'tv' },
	{ genre: 1487, key: 'music' }
] as const;

export const REGIONS =
	`us dz ar au at az bh bd by be bo ba br bg kh ca cl hk co cr hr cy cz dk do ec eg sv ee fi fr
	ge de gh gr gt hn hu is in id iq ie il it jm jp jo kz ke kr kw la lv lb ly li lt lu mk my mt mx
	me ma np nl nz ni ng no om pk pa pg py pe ph pl pt pr qa ro ru sa sn rs sg sk si za es lk se ch
	tw tz th tn tr ug ua ae gb uy ve vn ye zw`.split(/\s+/);

/** The country of the first system language that names one ("es-HN"), or the US. */
export function defaultRegion(languages: readonly string[]): string {
	for (const tag of languages) {
		const region = tag
			.split('-')
			.slice(1)
			.find((p) => /^[a-z]{2}$/i.test(p))
			?.toLowerCase();
		if (region && REGIONS.includes(region)) return region;
	}
	return 'us';
}

/** A country's name in the app's language, or its code where the webview doesn't know it. */
export function regionName(code: string, locale: string): string {
	const upper = code.toUpperCase();
	try {
		return new Intl.DisplayNames([locale], { type: 'region' }).of(upper) ?? upper;
	} catch {
		return upper;
	}
}

type Heard = { positionMs: number; finished: boolean; title: string; updatedAt: number };
/** "Continue listening": the episodes left half way, the last one heard first. */
export const unfinished = <T extends Heard>(all: readonly T[]): T[] =>
	all
		.filter((p) => !p.finished && p.positionMs > 0 && p.title.trim())
		.sort((a, b) => b.updatedAt - a.updatedAt)
		.slice(0, 15);

/** Episodes by season, in the order the feed brings them. */
export function bySeason<T extends { season?: number | null }>(
	episodes: readonly T[]
): { season: number | null; episodes: { episode: T; index: number }[] }[] {
	const groups = new Map<number | null, { episode: T; index: number }[]>();
	episodes.forEach((episode, index) => {
		const season = episode.season ?? null;
		const group = groups.get(season);
		if (group) group.push({ episode, index });
		else groups.set(season, [{ episode, index }]);
	});
	return [...groups].map(([season, episodes]) => ({ season, episodes }));
}

export const minuteOf = (ms: number): number => Math.floor(ms / 60_000);
