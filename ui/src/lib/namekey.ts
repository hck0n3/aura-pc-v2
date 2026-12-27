/** An artist's name as it is compared: no capitals, accents or signs. A name of signs alone is itself. */
export function nameKey(name: string): string {
	const plain = name.normalize('NFKD').replace(/\p{Mn}+/gu, '').toLowerCase().trim();
	return plain.replace(/[^\p{L}\p{N}\p{M}]+/gu, ' ').trim() || plain;
}
