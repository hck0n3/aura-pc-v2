// A playlist's cover (`PlaylistCover.svelte`), by the rules of Aura on Android, so a list looks the
// same on both, only that here every playlist wears it, also with a cover of its own (the owner's call): AuraFramedCover.kt, AuraGeneratedCover.kt and AuraListCollage.kt.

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

/** Spotify's own grid names its four covers in the address, so its first one can be asked for. */
export const firstCover = (url: string | null | undefined): string | undefined =>
	url?.replace(
		/^https:\/\/mosaic\.scdn\.co\/\d+\/([0-9a-f]{40})(?:[0-9a-f]{40}){3}$/,
		'https://i.scdn.co/image/$1'
	);

/**
 * YouTube's automatic picture of a list is its first four covers in a 2x2 grid, and Aura shows only
 * the first. It is told exactly: only a size in the address, and always 1000px when asked for 1200,
 * which no other picture of that shape is (measured for Android's registry, row 1236).
 */
const COLLAGE = /^https:\/\/yt3\.(?:ggpht|googleusercontent)\.com\/[^?#=\s]+=s\d+$/;
const COLLAGE_SIDE = 1000;
export const maybeCollage = (url: string | null | undefined): boolean => COLLAGE.test(url ?? '');

// The answers outlive the launch: an address names one picture for good, and a list whose answer is
// known draws its cover at once.
const KEPT = 'aura_collages';
const KEEP = 600;
/** A guest leaves nothing behind (`guest.ts`). */
const isGuest = (globalThis as { __auraGuest?: boolean }).__auraGuest === true;
const known = new Map<string, boolean>();
try {
	for (const [url, yes] of JSON.parse(localStorage.getItem(KEPT) ?? '[]')) known.set(url, !!yes);
} catch {
	// no window (the checks), or not ours: ask again
}
let saving = false;
function keep(url: string, yes: boolean) {
	known.set(url, yes);
	if (saving || isGuest) return;
	saving = true;
	setTimeout(() => {
		saving = false;
		try {
			localStorage.setItem(KEPT, JSON.stringify([...known].slice(-KEEP).map(([u, y]) => [u, +y])));
		} catch {
			// full: this launch still knows
		}
	}, 2000);
}

const asked = (url: string) => url.replace(/=s\d+$/, '=s1200');
const asking = new Map<string, Promise<boolean>>();

/** `isCollage`, when the answer is already here. */
export const knownCollage = (url: string): boolean | undefined => known.get(asked(url));

/**
 * Asks for the picture once to read its size; one that can't be read counts as whole. The size is in
 * the file's first bytes, so the rest of a 1200px picture is not waited for, nor downloaded.
 */
export function isCollage(url: string): Promise<boolean> {
	const src = asked(url);
	const told = known.get(src);
	if (told !== undefined) return Promise.resolve(told);
	let answer = asking.get(src);
	if (!answer) {
		answer = new Promise<boolean>((resolve) => {
			const img = new Image();
			let timer: ReturnType<typeof setInterval>;
			const done = (yes: boolean, read: boolean) => {
				clearInterval(timer);
				img.onload = img.onerror = null;
				img.src = '';
				asking.delete(src);
				if (read) keep(src, yes); // offline: ask again next time
				resolve(yes);
			};
			const look = () => {
				if (img.naturalWidth)
					done(img.naturalWidth === COLLAGE_SIDE && img.naturalHeight === COLLAGE_SIDE, true);
			};
			img.onload = look;
			img.onerror = () => done(false, false);
			img.src = src;
			timer = setInterval(look, 30);
		});
		asking.set(src, answer);
	}
	return answer;
}
