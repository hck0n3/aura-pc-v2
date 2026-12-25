// A playlist's cover (`PlaylistCover.svelte`), by the rules of Aura on Android, so a list looks the
// same on both: AuraFramedCover.kt, AuraGeneratedCover.kt and AuraListCollage.kt.

/** The new design's twelve grounds, 30 degrees of hue apart (`AuraFlatGround.toneArgb`). */
const HUES = 12;
const SATURATION = 25;

/** Java's `String.hashCode`, which is what picks the colour there. */
const hash = (s: string): number => {
	let h = 0;
	for (let i = 0; i < s.length; i++) h = (Math.imul(h, 31) + s.charCodeAt(i)) | 0;
	return h;
};

/** The hue of a list's frame, from its YouTube id. */
export const hueOf = (id: string): number =>
	(((hash(id.replace(/^VL/, '')) & 0x7fffffff) % HUES) * 360) / HUES;

const luminance = (hue: number, light: number): number => {
	const chroma = (1 - Math.abs(2 * light - 1)) * (SATURATION / 100);
	const channel = (n: number) => {
		const k = (n + hue / 30) % 12;
		const v = light - (chroma / 2) * Math.max(-1, Math.min(k - 3, 9 - k, 1));
		return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
	};
	return 0.2126 * channel(0) + 0.7152 * channel(8) + 0.0722 * channel(4);
};
export const whiteContrast = (hue: number, light: number): number =>
	1.05 / (luminance(hue, light) + 0.05);

/** The middle of the player's tones, darker where white wouldn't read on it. */
export function lightOf(hue: number): number {
	let light = 0.335;
	while (light > 0 && whiteContrast(hue, light) < 4.5) light -= 0.02;
	return light;
}

/** The colour shading down to the foot. */
export function groundOf(id: string): string {
	const hue = hueOf(id);
	const at = (light: number) => `hsl(${hue} ${SATURATION}% ${(light * 100).toFixed(1)}%)`;
	return `linear-gradient(${at(lightOf(hue))}, ${at(lightOf(hue) * 0.65)})`;
}

/**
 * Whether a list wears the frame: its picture is YouTube's, or it has none. A cover somebody uploaded
 * by hand, one picked on this machine and Spotify's own artwork stay as they are.
 */
export function isFramed(url: string | null | undefined): boolean {
	if (!url) return true;
	if (url.includes('studio_square_thumbnail')) return false;
	return /^https:\/\/([\w-]+\.)*(ytimg|googleusercontent|ggpht)\.com\//.test(url);
}

/**
 * YouTube's automatic picture of a list is its first four covers in a 2x2 grid, and Aura shows only
 * the first. It is told exactly: only a size in the address, and always 1000px when asked for 1200,
 * which no other picture of that shape is (measured for Android's registry, row 1236).
 */
const COLLAGE = /^https:\/\/yt3\.(?:ggpht|googleusercontent)\.com\/[^?#=\s]+=s\d+$/;
const COLLAGE_SIDE = 1000;
export const maybeCollage = (url: string | null | undefined): boolean => COLLAGE.test(url ?? '');

const known = new Map<string, Promise<boolean>>();
/** Asks for the picture once to read its size; one that can't be read counts as whole. */
export function isCollage(url: string): Promise<boolean> {
	const asked = url.replace(/=s\d+$/, '=s1200');
	let answer = known.get(asked);
	if (!answer) {
		answer = new Promise((resolve) => {
			const img = new Image();
			img.onload = () =>
				resolve(img.naturalWidth === COLLAGE_SIDE && img.naturalHeight === COLLAGE_SIDE);
			img.onerror = () => {
				known.delete(asked); // offline: ask again next time
				resolve(false);
			};
			img.src = asked;
		});
		known.set(asked, answer);
	}
	return answer;
}
