// A piece of a lyric as a picture to share, the card Aura on Android makes (`LyricsImageCard.kt`):
// the cover with the song and its artist on top, the lines in the middle, Aura at the foot. Drawn on
// a canvas on this computer.
import { artworkAccent } from './artcolor';
import { missingThumb, thumb } from './thumb';
import { fitText, wrapText } from './wrappedlook';

export const GROUNDS = ['solid', 'blur', 'gradient'] as const;
export type Ground = (typeof GROUNDS)[number];

export interface LyricCard {
	lines: string[];
	title: string;
	artists: string;
	cover?: string | null;
}

const [W, H, M] = [1080, 1350, 90];
const ROOM = W - 2 * M;
const FACE = '"Inter Variable", sans-serif';
const DARK = '#121212';
const COVER = 168;

async function picture(url: string | null | undefined): Promise<HTMLImageElement | null> {
	const src = thumb(url, 800);
	if (!src) return null;
	try {
		const img = new Image();
		img.crossOrigin = 'anonymous';
		img.src = src;
		await img.decode();
		return missingThumb(img) ? null : img;
	} catch {
		return null;
	}
}

/** The middle of `img`, filling the box. */
function fill(
	ctx: CanvasRenderingContext2D,
	img: HTMLImageElement | HTMLCanvasElement,
	x: number,
	y: number,
	w: number,
	h: number
) {
	const scale = Math.max(w / img.width, h / img.height);
	const [sw, sh] = [w / scale, h / scale];
	ctx.drawImage(img, (img.width - sw) / 2, (img.height - sh) / 2, sw, sh, x, y, w, h);
}

/** Blurred by shrinking it and stretching it back in steps: WebKit's canvas has no `filter`. */
function blurred(img: HTMLImageElement): HTMLCanvasElement {
	let from: HTMLImageElement | HTMLCanvasElement = img;
	for (const side of [96, 24, 8, 32, 128]) {
		const c = document.createElement('canvas');
		c.width = c.height = side;
		const ctx = c.getContext('2d')!;
		ctx.imageSmoothingQuality = 'high';
		fill(ctx, from, 0, 0, side, side);
		from = c;
	}
	return from as HTMLCanvasElement;
}

export async function drawLyricCard(card: LyricCard, ground: Ground): Promise<Blob> {
	const canvas = document.createElement('canvas');
	[canvas.width, canvas.height] = [W, H];
	const ctx = canvas.getContext('2d');
	if (!ctx) throw new Error('no canvas');
	const [cover, accent] = await Promise.all([
		picture(card.cover),
		ground === 'gradient' && card.cover ? artworkAccent(thumb(card.cover, 226) ?? '') : null,
		...[500, 700].map((w) => document.fonts.load(`${w} 40px ${FACE}`))
	] as const);

	ctx.fillStyle = DARK;
	ctx.fillRect(0, 0, W, H);
	ctx.imageSmoothingQuality = 'high';
	if (ground === 'blur' && cover) {
		fill(ctx, blurred(cover), 0, 0, W, H);
		// The words are white whatever the cover is.
		ctx.fillStyle = 'rgba(0,0,0,.45)';
		ctx.fillRect(0, 0, W, H);
	} else if (ground === 'gradient' && accent) {
		const g = ctx.createLinearGradient(0, 0, W, H);
		g.addColorStop(0, accent);
		g.addColorStop(1, DARK);
		ctx.fillStyle = g;
		ctx.fillRect(0, 0, W, H);
		ctx.fillStyle = 'rgba(0,0,0,.35)';
		ctx.fillRect(0, 0, W, H);
	}

	ctx.textBaseline = 'alphabetic';
	const font = (weight: number, size: number) => (ctx.font = `${weight} ${size}px ${FACE}`);
	const wide = (s: string) => ctx.measureText(s).width;
	/** `text` whole, in as many lines and as small as it takes, from `y` down. */
	const block = (text: string, weight: number, max: number, lines: number, room: number) => {
		font(weight, 100);
		return fitText(text, room, wide, { max, min: 20, lines });
	};

	const x = cover ? M + COVER + 40 : M;
	if (cover) {
		ctx.save();
		ctx.beginPath();
		ctx.roundRect(M, M, COVER, COVER, 16);
		ctx.clip();
		fill(ctx, cover, M, M, COVER, COVER);
		ctx.restore();
	}
	const title = block(card.title, 700, 54, 2, W - M - x);
	const artists = block(card.artists || ' ', 500, 38, 2, W - M - x);
	const [tl, al] = [title.size * 1.18, artists.size * 1.25];
	let y = M + (COVER - tl * title.lines.length - al * artists.lines.length - 8) / 2;
	ctx.fillStyle = '#ffffff';
	font(700, title.size);
	for (const l of title.lines) ctx.fillText(l, x, (y += tl) - title.size * 0.25);
	y += 8;
	ctx.fillStyle = 'rgba(255,255,255,.72)';
	font(500, artists.size);
	for (const l of artists.lines) ctx.fillText(l, x, (y += al) - artists.size * 0.25);

	// Every line of the lyric starts a line of its own; the longest ones set the size of them all.
	const [top, bottom] = [M + COVER + 60, H - M - 80];
	const set = (size: number) => {
		font(700, size);
		return card.lines.flatMap((l) => wrapText(l, ROOM, wide));
	};
	let size = 84;
	let rows = set(size);
	while (size > 30 && (rows.length * size * 1.3 > bottom - top || rows.some((r) => wide(r) > ROOM)))
		rows = set((size -= 2));
	ctx.fillStyle = '#ffffff';
	ctx.textAlign = 'center';
	const start = top + (bottom - top - rows.length * size * 1.3) / 2;
	rows.forEach((r, i) => ctx.fillText(r, W / 2, start + size * (1 + i * 1.3)));

	ctx.fillStyle = 'rgba(255,255,255,.72)';
	font(700, 32);
	ctx.letterSpacing = '4px';
	ctx.fillText('AURA HI-RES', W / 2, H - M);
	return new Promise((done, fail) =>
		canvas.toBlob((b) => (b ? done(b) : fail(new Error('no picture'))), 'image/png')
	);
}
