// Videos without a large picture. `thumb` asks for the 1280x720 one wherever a frame is drawn big,
// and about one upload in three never had it: YouTube answers with an error, or with a grey 120x90
// picture. The one the row came with takes its place here, once for every surface, before the
// image's own `onerror` gives the cover up.
import { missingThumb, smallFrame } from './thumb';

/** For `onMount`: watch every image on the page until the page goes. */
export function sharpFrames(): () => void {
	const step = (e: Event) => {
		const img = e.target;
		if (!(img instanceof HTMLImageElement)) return;
		if (e.type === 'load' && !missingThumb(img)) return;
		// The one drawn, which `srcset` may have chosen.
		const small = smallFrame(img.currentSrc) ?? smallFrame(img.src);
		if (!small) return;
		e.stopImmediatePropagation();
		img.removeAttribute('srcset');
		img.src = small;
	};
	// Neither event bubbles, but both are captured on the way down. From the document: a `load` never
	// passes through the window.
	document.addEventListener('error', step, true);
	document.addEventListener('load', step, true);
	return () => {
		document.removeEventListener('error', step, true);
		document.removeEventListener('load', step, true);
	};
}
