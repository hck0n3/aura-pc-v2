// How a picture's quality is named, as in Aura for Android (VideoModePlanning.kt).

const HEIGHTS = [2160, 1440, 1080, 720, 480, 360, 240, 144];

/** The quality a frame of this size goes by, either way up: 1920x800 is 1080p. 0 for none yet.
 *  Same rule as `video_quality` in crates/innertube. */
export function videoQuality(width: number, height: number): number {
	if (!width || !height) return 0;
	const frame = Math.max(Math.min(width, height), Math.floor((Math.max(width, height) * 9) / 16));
	return HEIGHTS.reduce((a, b) => (Math.abs(b - frame) < Math.abs(a - frame) ? b : a));
}

export function qualityName(height: number): string {
	if (height >= 2160) return '4K';
	if (height >= 1440) return '2K';
	if (height >= 1080) return 'FullHD';
	if (height >= 720) return 'HD';
	return `${height}p`;
}
