// The photos of the artists a period's page and story name. They only live on the artists' own pages,
// which `artistPage` keeps; until one lands the cover of their most-heard song stands in for it.
import type { TopArtist } from './api';
import { artistPage } from './browse';

export function artistPhotos(artists: () => (TopArtist | null | undefined)[]) {
	let faces = $state<Record<string, string>>({});
	let wide = $state<Record<string, string>>({});
	const ids = $derived([...new Set(artists().map((a) => a?.id))].join(' '));
	$effect(() => {
		for (const id of ids.split(' ')) {
			if (!id.startsWith('UC')) continue;
			void artistPage(id).then((p) => {
				const face = p?.avatar ?? p?.thumbnail;
				if (face) faces = { ...faces, [id]: face };
				if (p?.thumbnail) wide = { ...wide, [id]: p.thumbnail };
			});
		}
	});
	return {
		get faces() {
			return faces;
		},
		/** The header of their page, wide enough for one of ours. */
		get wide() {
			return wide;
		}
	};
}
