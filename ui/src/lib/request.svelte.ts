// "Ask for music" as the UI holds it: Rust owns the request (`request/session.rs`) and sends it whole
// on every change, so leaving the page and coming back shows the same thing.
import * as api from './api';
import { isGuest } from './guest';
import { toast } from './player.svelte';

export const request = $state<{ now: api.MusicRequest; focus: api.MusicFocus; field: string; last: string }>({
	now: { phase: { kind: 'idle' }, seen: [], found: null, history: [] },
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
	await api.onMusicRequest((now) => {
		request.now = now;
		noteCover(now);
	});
	request.now = await api.getMusicRequest();
}

export function ask(text: string) {
	if (!text.trim() || request.now.phase.kind === 'working') return;
	request.last = text;
	api.askForMusic(text, request.focus).catch((e) => toast(String(e)));
}

/** The first cover each request of the history found, for its pill. A guest's are kept apart. */
const COVERS_KEY = isGuest ? 'request_covers:guest' : 'request_covers';
function readCovers(): Record<string, string> {
	try {
		return JSON.parse(localStorage.getItem(COVERS_KEY) ?? '{}') ?? {};
	} catch {
		return {};
	}
}
export const covers = $state({ of: readCovers() });

function noteCover({ found, history }: api.MusicRequest) {
	const cover = found?.songs[0]?.thumbnail;
	const next = Object.fromEntries(
		history.flatMap((text) => {
			const own = text === found?.typed.trim() ? cover : covers.of[text];
			return own ? [[text, own]] : [];
		})
	);
	const text = JSON.stringify(next);
	if (text === JSON.stringify(covers.of)) return;
	covers.of = next;
	localStorage.setItem(COVERS_KEY, text);
}
