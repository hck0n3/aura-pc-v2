// The music video in a small window over everything else (`float.rs`, `FloatVideo.svelte`).
import { getCurrentWindow } from '@tauri-apps/api/window';
import * as api from './api';
import { openPlayer, toast, ui } from './player.svelte';

let busy = false;

export async function openFloat() {
	if (busy || ui.float) return;
	busy = true;
	// The app keeps this size behind the picture: laid out again for a tiny window, every list would
	// lose its place.
	ui.float = { w: window.innerWidth, h: window.innerHeight };
	ui.theaterOpen = false;
	try {
		await api.floatWindow(true);
	} catch (e) {
		ui.float = null;
		toast.error(String(e));
	} finally {
		busy = false;
	}
}

/** Back to the app on its big player, or out of the way with the music still on. */
export async function closeFloat(to: 'player' | 'away') {
	if (busy || !ui.float) return;
	busy = true;
	try {
		await api.floatWindow(false);
		if (to === 'player') openPlayer();
		else await getCurrentWindow().minimize();
	} catch (e) {
		toast.error(String(e));
	} finally {
		ui.float = null;
		busy = false;
	}
}
