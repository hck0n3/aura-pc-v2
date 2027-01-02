// The microphone, as the 16 kHz mono samples a song is recognized from (Rust `recognize.rs`).

export const RATE = 16_000;

/** 16-bit little-endian samples in base64, the way the command takes them. */
export function encode(samples: Float32Array): string {
	const bytes = new Uint8Array(samples.length * 2);
	const view = new DataView(bytes.buffer);
	samples.forEach((s, i) =>
		view.setInt16(i * 2, Math.round(Math.max(-1, Math.min(1, s)) * 32767), true)
	);
	let out = '';
	for (let i = 0; i < bytes.length; i += 0x8000)
		out += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
	return btoa(out);
}

export interface Recording {
	/** Resolves once this many seconds are in, with everything heard so far. */
	first(seconds: number): Promise<string>;
	stop(): void;
}

/** Rejects like `getUserMedia`: `NotAllowedError`, `NotFoundError`. */
export async function record(onlevel: (level: number) => void): Promise<Recording> {
	if (!navigator.mediaDevices?.getUserMedia) throw new DOMException('', 'NotFoundError');
	// The three are made for a voice: they take the music out.
	const stream = await navigator.mediaDevices.getUserMedia({
		audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false }
	});
	const ctx = new AudioContext();
	const source = ctx.createMediaStreamSource(stream);
	// Deprecated, and the one that runs in all three webviews without a module to load.
	const tap = ctx.createScriptProcessor(4096, 1, 1);
	const mute = ctx.createGain();
	mute.gain.value = 0;
	const chunks: Float32Array[] = [];
	let length = 0;
	let wake = () => {};
	tap.onaudioprocess = (e) => {
		const chunk = new Float32Array(e.inputBuffer.getChannelData(0));
		chunks.push(chunk);
		length += chunk.length;
		onlevel(Math.sqrt(chunk.reduce((sum, s) => sum + s * s, 0) / chunk.length));
		wake();
	};
	// A processor only runs while it leads to the speakers, so it does, silently.
	source.connect(tap).connect(mute).connect(ctx.destination);
	await ctx.resume();

	return {
		async first(seconds) {
			while (length < seconds * ctx.sampleRate) await new Promise<void>((r) => (wake = r));
			const heard = new AudioBuffer({ length, sampleRate: ctx.sampleRate });
			let at = 0;
			for (const chunk of chunks) {
				heard.copyToChannel(chunk as Float32Array<ArrayBuffer>, 0, at);
				at += chunk.length;
			}
			const off = new OfflineAudioContext(1, Math.floor(heard.duration * RATE), RATE);
			const play = off.createBufferSource();
			play.buffer = heard;
			play.connect(off.destination);
			play.start();
			return encode((await off.startRendering()).getChannelData(0));
		},
		stop() {
			tap.onaudioprocess = null;
			for (const track of stream.getTracks()) track.stop();
			ctx.close().catch(() => {});
		}
	};
}
