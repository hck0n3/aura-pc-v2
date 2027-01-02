// How much of a list its shuffle has played. Kept out of the component so it can be checked without
// a DOM (`shufflememory.check.ts`).

/**
 * `lap` is every song the shuffle of this list has played since it last started over, songs since
 * taken out of the list included. `more`: the list has pages that aren't loaded, so the lap can't be
 * matched against it and its length isn't known.
 */
export function shuffleProgress(
	lap: string[],
	items: { video_id: string }[],
	more = false
): { heard: number; total?: number } {
	const known = new Set(lap);
	if (more) return { heard: known.size };
	const own = new Set(items.map((i) => i.video_id));
	return { heard: [...own].filter((id) => known.has(id)).length, total: own.size };
}
