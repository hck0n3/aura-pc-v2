// A recap card as a picture to share: 1080x1920, the shape of a story, drawn on a canvas on this
// computer. Pictures that can't be read (offline, no CORS) leave their space empty.
import type { CardView } from './wrappedview';
import { missingThumb, thumb } from './thumb';

const [W, H, M] = [1080, 1920, 90];

async function load(src: string | undefined) {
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

/** The size asked for, or the picture as it came: not every video has a big one. */
const picture = async (url: string | null | undefined, px: number) =>
	(await load(thumb(url, px))) ?? load(thumb(url, 226));

/** `text` in as many lines as it takes, `max` at most, the last one cut with an ellipsis. */
function wrap(ctx: CanvasRenderingContext2D, text: string, width: number, max: number): string[] {
	const fits = (s: string) => ctx.measureText(s).width <= width;
	const cut = (s: string) => {
		if (fits(s)) return s;
		while (s && !fits(`${s}…`)) s = s.slice(0, -1);
		return `${s.trimEnd()}…`;
	};
	const lines: string[] = [];
	let line = '';
	for (const word of text.split(/\s+/)) {
		const longer = line ? `${line} ${word}` : word;
		if (fits(longer) || !line) line = longer;
		else {
			lines.push(line);
			line = word;
		}
	}
	lines.push(line);
	if (lines.length > max) lines.splice(max - 1, Infinity, lines.slice(max - 1).join(' '));
	return lines.map(cut);
}

export async function drawCard(v: CardView): Promise<Blob> {
	const canvas = document.createElement('canvas');
	canvas.width = W;
	canvas.height = H;
	const ctx = canvas.getContext('2d');
	if (!ctx) throw new Error('no canvas');
	// The app's own colours and fonts, whatever the theme. A canvas reads no CSS variables.
	const css = getComputedStyle(document.documentElement);
	const accent = css.getPropertyValue('--primary').trim() || '#3FE7CE';
	const heading = css.getPropertyValue('--font-heading').trim() || 'sans-serif';
	const sans = css.getPropertyValue('--font-sans').trim() || 'sans-serif';
	const [cover, ...covers] = await Promise.all([
		picture(v.cover, 720),
		...(v.list ?? []).map((l) => picture(l.cover, 226))
	]);

	ctx.fillStyle = '#000';
	ctx.fillRect(0, 0, W, H);
	const glow = ctx.createRadialGradient(W * 0.8, 0, 0, W * 0.8, 0, H * 0.75);
	glow.addColorStop(0, accent);
	glow.addColorStop(1, 'transparent');
	ctx.globalAlpha = 0.35;
	ctx.fillStyle = glow;
	ctx.fillRect(0, 0, W, H);
	ctx.globalAlpha = 1;
	ctx.textBaseline = 'top';

	const art = (img: HTMLImageElement | null, x: number, y: number, size: number, round: boolean) => {
		ctx.save();
		ctx.beginPath();
		ctx.roundRect(x, y, size, size, round ? size / 2 : size * 0.06);
		ctx.clip();
		ctx.fillStyle = 'rgba(255,255,255,0.08)';
		ctx.fillRect(x, y, size, size);
		if (img) {
			// Fill the square from the middle of the picture, never stretch it.
			const side = Math.min(img.naturalWidth, img.naturalHeight);
			const [sx, sy] = [(img.naturalWidth - side) / 2, (img.naturalHeight - side) / 2];
			ctx.drawImage(img, sx, sy, side, side, x, y, size, size);
		}
		ctx.restore();
	};
	const write = (text: string, font: string, color: string, x: number, width: number, lead: number, max: number) => {
		ctx.font = font;
		ctx.fillStyle = color;
		for (const line of wrap(ctx, text, width, max)) {
			ctx.fillText(line, x, y);
			y += lead;
		}
	};

	let y = 150;
	const full = W - 2 * M;
	write(v.kicker, `600 44px ${sans}`, accent, M, full, 56, 2);
	y += 40;
	if (cover && !v.list) {
		art(cover, M, y, 640, !!v.round);
		y += 700;
	}
	if (v.big) {
		write(v.big, `700 ${v.big.length > 24 ? 84 : 112}px ${heading}`, '#fff', M, full, v.big.length > 24 ? 98 : 126, 3);
		y += 24;
	}
	for (const line of v.lines) {
		write(line, `400 42px ${sans}`, 'rgba(255,255,255,0.78)', M, full, 56, 3);
		y += 14;
	}
	if (v.bars) {
		y += 40;
		const step = full / v.bars.length;
		ctx.fillStyle = accent;
		v.bars.forEach((b, i) => {
			const h = Math.max(6, b * 300);
			ctx.beginPath();
			ctx.roundRect(M + i * step, y + 300 - h, step * 0.7, h, 6);
			ctx.fill();
		});
		y += 350;
	}
	if (v.stats) {
		y += 30;
		const top = y;
		v.stats.forEach((s, i) => {
			const x = M + (i % 2) * (full / 2);
			y = top + Math.floor(i / 2) * 190;
			write(s.value, `700 84px ${heading}`, '#fff', x, full / 2 - 30, 96, 1);
			write(s.label, `400 36px ${sans}`, 'rgba(255,255,255,0.7)', x, full / 2 - 30, 48, 1);
		});
	}
	v.list?.forEach((l, i) => {
		y += 30;
		const top = y;
		art(covers[i], M, top, 170, !!v.round);
		y = top + 28;
		write(l.title, `600 48px ${heading}`, '#fff', M + 205, full - 205, 62, 1);
		write(l.detail, `400 36px ${sans}`, 'rgba(255,255,255,0.7)', M + 205, full - 205, 48, 1);
		y = top + 170;
	});
	y = H - 130;
	write('Aura Hi-Res', `700 54px ${heading}`, '#fff', M, full, 60, 1);

	return new Promise((resolve, reject) =>
		canvas.toBlob((b) => (b ? resolve(b) : reject(new Error('no picture'))), 'image/png')
	);
}
