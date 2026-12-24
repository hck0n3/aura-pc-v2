// "Ask for music" as the UI holds it: Rust owns the request (`request/session.rs`) and sends it whole
// on every change, so leaving the page and coming back shows the same thing.
import * as api from './api';
import { toast } from './player.svelte';

export const request = $state<{ now: api.MusicRequest; focus: api.MusicFocus; field: string; last: string }>({
	now: { phase: { kind: 'idle' }, found: null, history: [] },
	/** The filter chosen, for the next request. */
	focus: 'all',
	/** What is in the text field. */
	field: '',
	/** What was asked last, to try it again. */
	last: ''
});

let connected = false;

export async function connectRequest() {
	if (connected) return;
	connected = true;
	await api.onMusicRequest((now) => (request.now = now));
	request.now = await api.getMusicRequest();
}

export function ask(text: string) {
	if (!text.trim() || request.now.phase.kind === 'working') return;
	request.last = text;
	api.askForMusic(text, request.focus).catch((e) => toast(String(e)));
}
