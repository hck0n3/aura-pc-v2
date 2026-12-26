// The short list of what a version brings, out of its release description. Pure, so
// `newsitems.check.ts` can run it under plain node.

export interface NewsItem {
	/** The part in bold before the colon; empty when the line has none. */
	title: string;
	text: string;
}

const plain = (s: string) =>
	s
		.replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
		.replace(/\*\*|`/g, '')
		.trim();

/** Every bullet, in order. Headings and loose paragraphs (the license line) are left out: this is read
 *  in a notice. `- 1. **Name:** one line.`, as Aura for Android numbers them, loses the number. */
export function newsItems(body: string): NewsItem[] {
	const out: NewsItem[] = [];
	for (const line of body.split(/\r?\n/)) {
		const item = line.match(/^\s*[-*•]\s+(?:\d+\.\s+)?(.+)$/)?.[1];
		if (!item) continue;
		const named = item.match(/^\*\*(.+?)\*\*:?\s*(.*)$/);
		const title = named ? plain(named[1]).replace(/:$/, '') : '';
		const text = plain(named ? named[2] : item);
		if (title || text) out.push({ title, text });
	}
	return out;
}
