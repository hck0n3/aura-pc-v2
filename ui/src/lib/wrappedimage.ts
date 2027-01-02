// A recap card as a picture to share: 1080x1920, the shape of a story, drawn on a canvas on this
// computer: the card's own colours and giant type (`wrappedlook.ts`). What there is to say is laid out
// down the page with the room left over shared between the blocks, so no card ends half empty.
import type { IconSvgElement } from '@hugeicons/svelte';
import { missingThumb, thumb } from './thumb';
import {
	fitText,
	GIANT_LEADING,
	GIANT_SPACING,
	GIANT_WEIGHT,
	wrapText,
	type Swatch
} from './wrappedlook';
import { runColumns, type CardView } from './wrappedview';

const [W, H, M] = [1080, 1920, 80];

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


const FACE = '"Inter Variable", sans-serif';
const ROOM = W - 2 * M;
const RULE = 6;

/** Something with a height, drawn from its top. */
interface Block {
	h: number;
	draw: (y: number) => void;
}

export async function drawCard(v: CardView, look: Swatch): Promise<Blob> {
	const canvas = document.createElement('canvas');
	canvas.width = W;
	canvas.height = H;
	const ctx = canvas.getContext('2d');
	if (!ctx) throw new Error('no canvas');
	const { ground, ink, pop } = look;
	const shadow = ink === '#ffffff' ? '#111111' : pop;
	const [first, rest] = [v.list?.[0], v.list?.slice(1) ?? []];
	await Promise.all([500, 700, 800, GIANT_WEIGHT].map((w) => document.fonts.load(`${w} 40px ${FACE}`)));
	const [cover, covers, others] = await Promise.all([
		picture(v.cover ?? first?.cover, 800),
		Promise.all((v.covers ?? []).map((c) => picture(c, 400))),
		Promise.all(rest.map((l) => picture(l.cover, 226)))
	]);

	ctx.textBaseline = 'alphabetic';
	const font = (weight: number, size: number, spacing = 0) => {
		ctx.font = `${weight} ${size}px ${FACE}`;
		ctx.letterSpacing = `${spacing * size}px`;
	};
	const wide = (s: string) => ctx.measureText(s).width;
	/** One line, cut with an ellipsis where it runs over. */
	const cut = (s: string, room: number) => {
		if (wide(s) <= room) return s;
		while (s && wide(`${s}…`) > room) s = s.slice(0, -1);
		return `${s.trimEnd()}…`;
	};

	/** The giant type. */
	const giant = (text: string, max: number, lines: number, room = ROOM) => {
		font(GIANT_WEIGHT, 100, GIANT_SPACING);
		return fitText(text, room, wide, { max, lines, min: 40 });
	};
	const giantBlock = (text: string, max: number, lines: number): Block => {
		const set = giant(text, max, lines);
		const lead = set.size * GIANT_LEADING;
		return {
			h: lead * set.lines.length,
			draw: (y) => {
				font(GIANT_WEIGHT, set.size, GIANT_SPACING);
				ctx.fillStyle = pop;
				set.lines.forEach((l, i) => ctx.fillText(cut(l, ROOM), M - 4, y + lead * i + set.size * 0.8));
			}
		};
	};
	const text = (s: string, size: number, weight = 700): Block => {
		font(weight, size);
		const lines = wrapText(s, ROOM, wide).slice(0, 4);
		return {
			h: lines.length * size * 1.25,
			draw: (y) => {
				font(weight, size);
				ctx.fillStyle = ink;
				lines.forEach((l, i) => ctx.fillText(cut(l, ROOM), M, y + size * (0.95 + i * 1.25)));
			}
		};
	};
	/** A picture filling the box from its middle, never stretched. */
	const fill = (img: HTMLImageElement | null, x: number, y: number, side: number, round = false) => {
		ctx.save();
		ctx.beginPath();
		if (round) ctx.arc(x + side / 2, y + side / 2, side / 2, 0, 7);
		else ctx.rect(x, y, side, side);
		ctx.clip();
		ctx.globalAlpha = 0.2;
		ctx.fillStyle = ink;
		ctx.fillRect(x, y, side, side);
		ctx.globalAlpha = 1;
		if (img) {
			const from = Math.min(img.naturalWidth, img.naturalHeight);
			// Faces sit in the upper part of a tall photo.
			const [sx, sy] = [(img.naturalWidth - from) / 2, (img.naturalHeight - from) * 0.25];
			ctx.drawImage(img, sx, sy, from, from, x, y, side, side);
		}
		ctx.restore();
	};
	/** Turned about its middle, with a hard shadow: `paint` draws from the box's own corner. */
	const tilted = (side: number, degrees: number, paint: () => void): Block => ({
		h: side * 1.08,
		draw: (y) => {
			ctx.save();
			ctx.translate(W / 2, y + side * 0.54);
			ctx.rotate((degrees * Math.PI) / 180);
			ctx.translate(-side / 2, -side / 2);
			ctx.fillStyle = shadow;
			ctx.fillRect(24, 24, side, side);
			ctx.fillStyle = ink;
			ctx.fillRect(0, 0, side, side);
			paint();
			ctx.restore();
		}
	});
	const framed = (img: HTMLImageElement | null, side: number, degrees: number) =>
		tilted(side, degrees, () => fill(img, 10, 10, side - 20));
	const rule = (y: number, height = RULE) => {
		ctx.fillStyle = ink;
		ctx.fillRect(M, y, ROOM, height);
	};
	/** Label on the left, value on the right, ruled. */
	const table = (rows: { label: string; value: string }[]): Block => ({
		h: rows.length * 112,
		draw: (top) =>
			rows.forEach((r, i) => {
				const y = top + i * 112;
				rule(y);
				font(700, 38);
				ctx.fillStyle = ink;
				ctx.fillText(r.label, M, y + 74);
				const room = ROOM - wide(r.label) - 40;
				const set = giant(r.value, 62, 1, room);
				font(GIANT_WEIGHT, set.size, GIANT_SPACING);
				const value = cut(set.lines.join(' '), room);
				ctx.fillStyle = pop;
				ctx.fillText(value, W - M - wide(value), y + 80);
			})
	});
	const ranked = (from: number): Block => ({
		h: rest.length * 140,
		draw: (top) =>
			rest.forEach((l, i) => {
				const y = top + i * 140;
				rule(y);
				font(GIANT_WEIGHT, 72, GIANT_SPACING);
				ctx.fillStyle = ink;
				ctx.fillText(String(i + from), M, y + 100);
				fill(others[i], M + 78, y + 24, 98, v.round);
				font(800, 42);
				ctx.fillText(cut(l.title, ROOM - 210), M + 206, y + 66);
				font(500, 32);
				ctx.fillText(cut(l.detail, ROOM - 210), M + 206, y + 110);
			})
	});
	const barChart = (height: number): Block => ({
		h: height + 50,
		draw: (y) => {
			const step = ROOM / v.bars!.length;
			const bar = step * 0.78;
			v.bars!.forEach((b, i) => {
				const tall = Math.max(8, b.at * height);
				const x = M + i * step + (step - bar) / 2;
				ctx.globalAlpha = b.top ? 1 : 0.3;
				ctx.fillStyle = b.top ? pop : ink;
				ctx.beginPath();
				ctx.roundRect(x, y + height - tall, bar, tall, [8, 8, 0, 0]);
				ctx.fill();
				ctx.globalAlpha = b.top ? 1 : 0.7;
				ctx.fillStyle = ink;
				font(800, 28);
				ctx.textAlign = 'center';
				if (b.label) ctx.fillText(b.label, x + bar / 2, y + height + 42);
				ctx.textAlign = 'left';
				ctx.globalAlpha = 1;
			});
		}
	});
	const numbers = (stats: { value: string; label: string }[]): Block => ({
		h: Math.ceil(stats.length / 2) * 180,
		draw: (top) =>
			stats.forEach((s, i) => {
				const [x, y] = [M + (i % 2) * (ROOM / 2 + 20), top + Math.floor(i / 2) * 180];
				ctx.fillStyle = ink;
				ctx.fillRect(x, y, ROOM / 2 - 20, RULE);
				font(GIANT_WEIGHT, 88, GIANT_SPACING);
				ctx.fillText(s.value, x, y + 92);
				font(700, 32);
				ctx.fillText(cut(s.label, ROOM / 2 - 20), x, y + 140);
			})
	});
	const emblem = (icon: IconSvgElement, side: number): Block =>
		tilted(side, 6, () => {
			ctx.save();
			ctx.translate(side * 0.2, side * 0.2);
			ctx.scale((side * 0.6) / 24, (side * 0.6) / 24);
			ctx.strokeStyle = ground;
			ctx.lineWidth = 1.6;
			ctx.lineCap = ctx.lineJoin = 'round';
			for (const [tag, a] of icon) {
				if (tag === 'path') ctx.stroke(new Path2D(String(a.d)));
				else if (tag === 'circle') {
					ctx.beginPath();
					ctx.arc(Number(a.cx), Number(a.cy), Number(a.r), 0, 7);
					ctx.stroke();
				}
			}
			ctx.restore();
		});

	const blocks: Block[] = [];
	/** The figure and what is said of it, kept together. */
	const said = (big: Block, lines = v.lines): Block => {
		const under = lines.map((l) => text(l, 44));
		return {
			h: under.reduce((h, l) => h + l.h + 14, big.h + 24),
			draw: (y) => {
				big.draw(y);
				y += big.h + 24;
				for (const l of under) {
					l.draw(y);
					y += l.h + 14;
				}
			}
		};
	};
	switch (v.kind) {
		case 'intro': {
			const n = covers.length >= 9 ? 3 : covers.length >= 4 ? 2 : 1;
			const side = (860 - (n - 1) * 20) / n;
			blocks.push(giantBlock(v.big!, 400, 2), {
				h: 900,
				draw: (y) => {
					ctx.save();
					ctx.translate(W / 2, y + 450);
					ctx.rotate(0.07);
					covers.slice(0, n * n).forEach((c, i) => {
						const [x, at] = [(i % n) * (side + 20) - 430, Math.floor(i / n) * (side + 20) - 430];
						ctx.fillStyle = shadow;
						ctx.fillRect(x + 12, at + 12, side, side);
						ctx.fillStyle = ink;
						ctx.fillRect(x, at, side, side);
						fill(c, x + 6, at + 6, side - 12);
					});
					ctx.restore();
				}
			});
			break;
		}
		case 'artists':
		case 'albums':
		case 'songs':
			blocks.push(
				said(giantBlock(first!.title.toUpperCase(), rest.length ? 190 : 260, 2), [first!.detail]),
				framed(cover, rest.length ? 460 : 860, 5)
			);
			if (rest.length) blocks.push(ranked(2));
			break;
		case 'minutes':
			blocks.push(said(giantBlock(v.big!.toUpperCase(), 300, 2)), numbers(v.stats!), barChart(420));
			break;
		case 'weekday':
		case 'hour':
			blocks.push(said(giantBlock(v.big!.toUpperCase(), 330, 2)), barChart(700));
			break;
		case 'sources':
			blocks.push(said(giantBlock(v.big!, 460, 1)), {
				h: 260 + v.bars!.length * 80,
				draw: (y) => {
					let x = M;
					v.bars!.forEach((b, i) => {
						const color = b.top ? pop : ink;
						ctx.globalAlpha = i > 1 ? 0.4 : 1;
						ctx.fillStyle = color;
						ctx.fillRect(x, y, Math.max(4, b.at * ROOM - 8), 200);
						ctx.fillRect(M, y + 250 + i * 80, 44, 44);
						ctx.globalAlpha = 1;
						x += b.at * ROOM;
						font(800, 42);
						ctx.fillStyle = ink;
						ctx.fillText(b.label ?? '', M + 68, y + 288 + i * 80);
					});
				}
			});
			break;
		case 'streak': {
			const shown = Math.min(v.run!, 63);
			const across = runColumns(shown);
			const step = ROOM / across;
			blocks.push(said(giantBlock(v.big!.toUpperCase(), 280, 3)), {
				h: Math.ceil(shown / across) * step,
				draw: (y) => {
					ctx.fillStyle = pop;
					for (let i = 0; i < shown; i++) {
						ctx.beginPath();
						ctx.roundRect(M + (i % across) * step + 6, y + Math.floor(i / across) * step + 6, step - 12, step - 12, 16);
						ctx.fill();
					}
				}
			});
			break;
		}
		case 'final':
			blocks.push(giantBlock(v.big!.toUpperCase(), 400, 2), framed(cover, 600, -4), table(v.rows!));
			break;
		default: {
			blocks.push(said(giantBlock((v.big ?? '').toUpperCase(), 280, 3)));
			if (v.icon) blocks.push(emblem(v.icon, 660));
			else if (v.leaf)
				blocks.push(
					tilted(720, 3, () => {
						ctx.fillStyle = ground;
						ctx.fillRect(10, 130, 700, 580);
						ctx.textAlign = 'center';
						font(GIANT_WEIGHT, 70);
						ctx.fillText(v.leaf!.month.toUpperCase(), 360, 94);
						ctx.fillStyle = ink;
						font(GIANT_WEIGHT, 440, GIANT_SPACING);
						ctx.fillText(v.leaf!.day, 350, 540);
						font(800, 56);
						ctx.fillText(v.leaf!.weekday, 360, 650);
						ctx.textAlign = 'left';
					})
				);
			else if (v.ring !== undefined)
				blocks.push({
					h: 800,
					draw: (y) => {
						ctx.lineWidth = 80;
						const ring = (part: number, color: string, alpha: number) => {
							ctx.globalAlpha = alpha;
							ctx.strokeStyle = color;
							ctx.beginPath();
							ctx.arc(W / 2, y + 400, 360, -Math.PI / 2, -Math.PI / 2 + part * 2 * Math.PI);
							ctx.stroke();
							ctx.globalAlpha = 1;
						};
						ring(1, ink, 0.22);
						ring(v.ring!, pop, 1);
						fill(cover, W / 2 - 300, y + 100, 600, true);
					}
				});
			else blocks.push(framed(cover, 820, 5));
		}
	}

	ctx.fillStyle = ground;
	ctx.fillRect(0, 0, W, H);
	// The card's word in outline behind it.
	const word = `${first?.title ?? v.big ?? v.kicker} `.toUpperCase().repeat(8);
	ctx.save();
	ctx.rotate((-8 * Math.PI) / 180);
	font(GIANT_WEIGHT, 230, -0.05);
	ctx.strokeStyle = ink;
	ctx.lineWidth = 3;
	ctx.globalAlpha = 0.13;
	for (let y = 120; y < H + 400; y += 225) ctx.strokeText(word.slice(0, 40), -320, y);
	ctx.restore();

	ctx.fillStyle = ink;
	font(800, 38, 0.1);
	ctx.fillText(cut(v.kicker.toUpperCase(), ROOM), M, 130);
	font(800, 46);
	ctx.fillText('Aura Hi-Res', M, H - 80);
	const [top, bottom] = [180, H - 170];
	const tall = blocks.reduce((sum, b) => sum + b.h, 0);
	let y = top + 20;
	const between = blocks.length > 1 ? (bottom - y - tall) / (blocks.length - 1) : 0;
	for (const b of blocks) {
		b.draw(y);
		y += b.h + Math.max(16, between);
	}

	return new Promise((resolve, reject) =>
		canvas.toBlob((b) => (b ? resolve(b) : reject(new Error('no picture'))), 'image/png')
	);
}
