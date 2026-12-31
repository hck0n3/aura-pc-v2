// When Aura counts as offline, the same rules as Aura on Android (`AutoOfflinePolicy.kt`). The
// switch is the user's and always wins. "By itself" is only what the pages show: it is worked out,
// never saved, and never stops the player, so a wrong guess costs a page and not the music.
//
// Pure, so `offlinepolicy.check.ts` can run it under plain Node.

export type Offline = 'manual' | 'auto' | null;

export function offlineNow(manual: boolean, auto: boolean, online: boolean): Offline {
	if (manual) return 'manual';
	return auto && !online ? 'auto' : null;
}

/** How long without a network before saying so: a change of wifi is over sooner. */
export const DEBOUNCE_MS = 2_500;

interface Net {
	set: (online: boolean) => void;
	/** Whether YouTube Music answers. */
	reach: () => Promise<boolean>;
	/** Run it after the debounce. Returns a cancel. */
	wait: (f: () => void) => () => void;
	/** Offline was declared: call `found` once the network may be back. */
	backOnline: () => void;
}

/** What the system says about the network, checked before it is believed: a virtual adapter or a
 *  VPN can make it say either thing wrongly. */
export function watchNetwork(net: Net) {
	let cancel: (() => void) | undefined;
	let out = false;
	return {
		lost(): void {
			if (out || cancel) return;
			cancel = net.wait(async () => {
				cancel = undefined;
				if (await net.reach()) return;
				out = true;
				net.set(false);
				net.backOnline();
			});
		},
		async found(): Promise<void> {
			cancel?.();
			cancel = undefined;
			if (!out) return;
			if (!(await net.reach())) return net.backOnline();
			out = false;
			net.set(true);
		}
	};
}
