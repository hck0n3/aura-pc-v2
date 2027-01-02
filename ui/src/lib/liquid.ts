// The lens behind every floating window and menu ("liquid glass"): what is under the pane is
// blurred, bent along the rim as a thick sheet of glass bends it, and pressed into a dark enough
// range for light text to win over a white cover as well as over a black one.
//
// It is one SVG filter per open pane, because the bend follows the pane's own size and corners.
// Chromium only: WebKit takes no SVG filter as a backdrop, and layout.css gives it a solid pane.

/** How the glass looks. Heights and widths in CSS pixels, levels from 0 (black) to 1 (white). */
export const GLASS = {
	blur: 8,
	/** How far in from the edge the glass is curved, where the pane has the room (see `curve`). */
	rim: 32,
	/** The most a point on the edge is moved, likewise. */
	bend: 65,
	saturation: 1.5,
	/** What black, mid grey and white behind the pane come out as. */
	levels: [0.04, 0.23, 0.33]
} as const;

/**
 * The curve a `w` x `h` pane has room for. In a low pane, such as a button, the full one crosses the
 * middle and reads past the far side, where there is no picture: the glass comes out empty along the
 * edge, around a dark box with square ends.
 */
export function curve(w: number, h: number) {
	const side = Math.min(w, h);
	return { rim: Math.min(GLASS.rim, side / 2), bend: Math.min(GLASS.bend, Math.max(0, side - 1)) };
}

/**
 * Where a point of a `w` x `h` pane with corners of radius `r` takes its picture from, as a push of
 * -1..1 on each axis: nothing over the flat middle, growing to a full push inwards at the edge.
 */
export function push(x: number, y: number, w: number, h: number, r: number, rim: number) {
	const cx = x - w / 2;
	const cy = y - h / 2;
	const qx = Math.abs(cx) - (w / 2 - r);
	const qy = Math.abs(cy) - (h / 2 - r);
	const corner = qx > 0 && qy > 0;
	const far = corner ? Math.hypot(qx, qy) : Math.max(qx, qy);
	// 0 where the curve starts, 1 on the edge.
	const t = Math.min(1, 1 + (far - r) / rim);
	if (t <= 0) return [0, 0];
	const k = 1 - Math.sqrt(1 - t * t);
	const nx = corner ? qx / far : qx > qy ? 1 : 0;
	const ny = corner ? qy / far : qx > qy ? 0 : 1;
	return [-Math.sign(cx) * nx * k, -Math.sign(cy) * ny * k];
}

/** The pushes as a picture an SVG filter can read: red moves across, green moves down. */
function lensMap(w: number, h: number, r: number, rim: number): string {
	// Half size: the curve is smooth, and the filter scales it back up.
	const canvas = document.createElement('canvas');
	canvas.width = Math.max(1, Math.round(w / 2));
	canvas.height = Math.max(1, Math.round(h / 2));
	const ctx = canvas.getContext('2d');
	if (!ctx) return '';
	const img = ctx.createImageData(canvas.width, canvas.height);
	for (let j = 0, o = 0; j < canvas.height; j++) {
		for (let i = 0; i < canvas.width; i++, o += 4) {
			const [dx, dy] = push(i * 2 + 1, j * 2 + 1, w, h, r, rim);
			img.data[o] = 128 + dx * 127;
			img.data[o + 1] = 128 + dy * 127;
			img.data[o + 2] = 128;
			img.data[o + 3] = 255;
		}
	}
	ctx.putImageData(img, 0, 0);
	return canvas.toDataURL();
}

let defs: SVGSVGElement | undefined;
let count = 0;

function filterMarkup(w: number, h: number, r: number): string {
	const levels = GLASS.levels.join(' ');
	const { rim, bend } = curve(w, h);
	const box = `x="0" y="0" width="${w}" height="${h}"`;
	return (
		`<feGaussianBlur stdDeviation="${GLASS.blur}" edgeMode="duplicate" result="soft"/>` +
		`<feImage href="${lensMap(w, h, r, rim)}" ${box} preserveAspectRatio="none" result="lens"/>` +
		`<feDisplacementMap in="soft" in2="lens" scale="${bend * 2}" xChannelSelector="R" yChannelSelector="G"/>` +
		`<feColorMatrix type="saturate" values="${GLASS.saturation}"/>` +
		`<feComponentTransfer>${['R', 'G', 'B'].map((c) => `<feFunc${c} type="table" tableValues="${levels}"/>`).join('')}</feComponentTransfer>`
	);
}

/**
 * Attach to a floating pane: `{@attach liquid}`, with `data-glass` in its markup for the look
 * (layout.css). Dialogs, popovers, selects and whatever `fitMenu` places have it already.
 */
export function liquid(el: HTMLElement): (() => void) | undefined {
	if (!document.documentElement.classList.contains('chromium')) return;
	if (!defs) {
		defs = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
		defs.setAttribute('aria-hidden', 'true');
		defs.style.cssText = 'position:absolute;width:0;height:0;pointer-events:none';
		document.body.append(defs);
	}
	const filter = document.createElementNS('http://www.w3.org/2000/svg', 'filter');
	filter.id = `liquid-${++count}`;
	filter.setAttribute('filterUnits', 'userSpaceOnUse');
	filter.setAttribute('primitiveUnits', 'userSpaceOnUse');
	filter.setAttribute('color-interpolation-filters', 'sRGB');
	// Named by a rule, not in the pane's own style: a pane that is placed again has that rewritten.
	const rule = document.createElement('style');
	rule.textContent = `[data-lens='${filter.id}']{--lens:url(#${filter.id})}`;
	document.head.append(rule);
	defs.append(filter);

	let size = '';
	const fit = () => {
		// The laid out size, not a client rect: panes open under a zoom. Nor offset*, which rounds: a
		// pane sized by its text is a fraction wider, and the lens would stop short of its edge.
		const style = getComputedStyle(el);
		const [w, h] = [parseFloat(style.width), parseFloat(style.height)];
		if (!w || !h) return;
		const r = Math.min(parseFloat(style.borderTopLeftRadius) || 0, w / 2, h / 2);
		if (size === (size = `${w} ${h} ${r}`)) return;
		el.dataset.lens = filter.id;
		for (const [k, v] of Object.entries({ x: 0, y: 0, width: w, height: h }))
			filter.setAttribute(k, String(v));
		filter.innerHTML = filterMarkup(w, h, r);
	};
	fit();
	const watch = new ResizeObserver(fit);
	watch.observe(el);
	return () => {
		watch.disconnect();
		filter.remove();
		rule.remove();
	};
}
