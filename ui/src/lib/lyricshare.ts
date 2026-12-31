// A piece of a lyric to send, as text or as a picture (`lyricimage.ts`). The rules and the text are
// the ones of Aura on Android (`Lyrics.kt`).
//
// Pure, so `lyricshare.check.ts` can run it under plain Node.

/** More would not fit in the picture at a size anyone can read. */
export const MAX_LINES = 5;

/** The lines picked once line `i` was clicked, in the order they are sung. Null: no room left. */
export function toggleLine(picked: number[], i: number): number[] | null {
	if (picked.includes(i)) return picked.filter((p) => p !== i);
	if (picked.length >= MAX_LINES) return null;
	return [...picked, i].sort((a, b) => a - b);
}

export function shareText(
	lines: string[],
	title: string,
	artists: string,
	link: string | null
): string {
	const song = [title, artists].filter(Boolean).join(' - ');
	return `"${lines.join('\n')}"\n\n${song}${link ? `\n${link}` : ''}`;
}
