// Whether the app should keep still: the system asks for less motion, or "High-performance mode" is
// on (a slow computer, `appearance.lite`).
import { MediaQuery } from 'svelte/reactivity';
import { appearance } from './theme.svelte';

const reduced = new MediaQuery('prefers-reduced-motion: reduce');

export const calm = {
	get current() {
		return reduced.current || appearance.lite;
	}
};
