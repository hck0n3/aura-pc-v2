// What the glass at the top of the window follows (`.top-glass` and the titlebar's own in layout.css).
// Observers, not scroll listeners: reading scrollTop on every scroll event forces a layout.

/** The page on screen has moved from its top. */
export const pageTop = $state({ scrolled: false });

const scrollerOf = (node: Element) => node.closest('[data-page-scroller], [data-app-main]');

/** On an element of no height at the very top of a page's scroller. */
export function topMark(node: HTMLElement) {
	const io = new IntersectionObserver(([e]) => (pageTop.scrolled = !e.isIntersecting), {
		root: scrollerOf(node)
	});
	io.observe(node);
	return () => {
		io.disconnect();
		pageTop.scrolled = false;
	};
}

/** On a sticky bar: `data-stuck` while it is pinned rather than in its place in the page. */
export function pinned(node: HTMLElement) {
	const root = scrollerOf(node);
	if (!root) return;
	const line = parseFloat(getComputedStyle(root).paddingTop) + 1;
	const io = new IntersectionObserver(
		([e]) =>
			node.toggleAttribute(
				'data-stuck',
				e.intersectionRatio < 1 && e.boundingClientRect.top < (e.rootBounds?.top ?? 0)
			),
		{ root, rootMargin: `-${line}px 0px 0px 0px`, threshold: [0, 0.5, 1] }
	);
	io.observe(node);
	return () => io.disconnect();
}
