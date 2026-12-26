// Dictating to "Ask for music". The microphone is read here and its samples go to Rust
// (`dictation.rs`), which writes them down as they come and tells when they are done talking.
import * as api from './api';
import { t } from './i18n.svelte';
import { encode } from './microphone';

export type Trouble = 'denied' | 'no_microphone' | 'nothing' | 'failed';

export const dictation = $state<{
	/** Null until it is known. */
	model: api.SpeechModel | null;
	stage: 'off' | 'opening' | 'listening';
	/** How loud the voice is, from 0 to 1. */
	level: number;
	trouble: Trouble | null;
}>({ model: null, stage: 'off', level: 0, trouble: null });

interface Session {
	id?: number;
	ontext: (text: string) => void;
	ondone: (text: string) => void;
	close: () => void;
}

let session: Session | null = null;
let connected: Promise<unknown> | undefined;

export function connectDictation() {
	connected ??= Promise.all([
		api.onSpeechModel((model) => (dictation.model = model)),
		api.onHeard(heard),
		api.getSpeechModel().then((model) => (dictation.model = model))
	]);
	return connected;
}

function heard(h: api.Heard) {
	if (!session || h.id !== session.id) return;
	if (h.kind === 'text') return session.ontext(h.text);
	const { ondone } = session;
	end(h.kind === 'done' ? null : h.kind);
	if (h.kind === 'done') ondone(h.text);
	// What failed may have been a damaged file, which is offered again.
	if (h.kind === 'failed') api.getSpeechModel().then((model) => (dictation.model = model));
}

function end(trouble: Trouble | null) {
	session?.close();
	session = null;
	dictation.stage = 'off';
	dictation.level = 0;
	dictation.trouble = trouble;
}

/** `ontext` gets the words so far, again and again; `ondone`, all of them once they are done. */
export async function dictate(ontext: Session['ontext'], ondone: Session['ondone']) {
	if (session) return;
	const mine: Session = { ontext, ondone, close: () => {} };
	session = mine;
	dictation.stage = 'opening';
	dictation.trouble = null;
	try {
		if (!navigator.mediaDevices?.getUserMedia) return end('no_microphone');
		const stream = await navigator.mediaDevices.getUserMedia({
			audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true }
		});
		const ctx = new AudioContext();
		mine.close = () => {
			for (const track of stream.getTracks()) track.stop();
			ctx.close().catch(() => {});
		};
		if (session !== mine) return mine.close();

		// One batch at a time, or they could arrive in another order.
		let waiting: Float32Array[] = [];
		let sending = false;
		const send = async () => {
			if (sending || mine.id === undefined) return;
			sending = true;
			while (waiting.length && session === mine) {
				const batch = new Float32Array(waiting.reduce((n, c) => n + c.length, 0));
				let at = 0;
				for (const chunk of waiting) {
					batch.set(chunk, at);
					at += chunk.length;
				}
				waiting = [];
				const goOn = await api.feedDictation(mine.id, encode(batch)).catch(() => false);
				// Over without a word of why: its last message is on its way, or it broke.
				if (!goOn) setTimeout(() => session === mine && end('failed'), 1000);
				if (!goOn) return;
			}
			sending = false;
		};

		// Deprecated, and the one that runs in all three webviews without a module to load.
		const tap = ctx.createScriptProcessor(4096, 1, 1);
		const mute = ctx.createGain();
		mute.gain.value = 0;
		tap.onaudioprocess = (e) => {
			if (session !== mine) return;
			const chunk = new Float32Array(e.inputBuffer.getChannelData(0));
			const loud = Math.sqrt(chunk.reduce((sum, s) => sum + s * s, 0) / chunk.length);
			dictation.level = Math.min(1, loud * 8);
			waiting.push(chunk);
			send();
		};
		// A processor only runs while it leads to the speakers, so it does, silently.
		ctx.createMediaStreamSource(stream).connect(tap).connect(mute).connect(ctx.destination);
		await ctx.resume();
		const id = await api.startDictation(ctx.sampleRate, t('request.voice_hint'));
		if (session !== mine) return void api.stopDictation(id);
		mine.id = id;
		dictation.stage = 'listening';
		send();
	} catch (e) {
		if (session !== mine) return;
		const name = e instanceof Error || e instanceof DOMException ? e.name : '';
		if (name === 'NotAllowedError' || name === 'SecurityError') end('denied');
		// WebKit's word for not having one is that nothing meets what was asked for.
		else if (name === 'NotFoundError' || name === 'OverconstrainedError') end('no_microphone');
		else end('failed');
	}
}

/** They are done: what was said is sent now. */
export function finishDictation() {
	if (session?.id !== undefined) api.finishDictation(session.id);
}

/** Nothing is sent. */
export function cancelDictation() {
	if (!session) return;
	if (session.id !== undefined) api.stopDictation(session.id);
	end(null);
}
