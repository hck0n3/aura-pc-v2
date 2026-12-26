/** Time left as "m:ss" or "h:mm:ss", rounded up so it reads 15:00 the moment it is set and never
 *  0:00 while there is still some left. */
export function countdown(ms: number): string {
	const total = Math.max(0, Math.ceil(ms / 1000));
	const h = Math.floor(total / 3600);
	const m = Math.floor((total % 3600) / 60);
	const ss = String(total % 60).padStart(2, '0');
	return h ? `${h}:${String(m).padStart(2, '0')}:${ss}` : `${m}:${ss}`;
}
