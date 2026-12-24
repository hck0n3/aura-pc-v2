import fallback from '$lib/assets/aura-cover-small.webp';

/**
 * `onerror` for a cover drawn as a plain <img> with nothing else to fall back on: swap in Aura's
 * picture (see `CoverFallback.svelte`) instead of leaving a hole.
 */
export function coverMissed(e: Event): void {
	const img = e.currentTarget as HTMLImageElement;
	if (img.src.endsWith(fallback)) return;
	img.removeAttribute('srcset');
	img.src = fallback;
}
