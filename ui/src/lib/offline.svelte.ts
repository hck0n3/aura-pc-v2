// Offline mode: the user's switch, or on its own while there is no network. See `offlinepolicy.ts`
// for the rules; Rust (`state.rs`, `offline_mode`) is what keeps the player off the network.
import * as api from './api';
import { DEBOUNCE_MS, offlineNow, watchNetwork } from './offlinepolicy';
import { whenBackOnline } from './reconnect';

const state = $state({ manual: false, auto: true, online: true });

export const offline = {
	/** 'manual', 'auto', or null while online. */
	get now() {
		return offlineNow(state.manual, state.auto, state.online);
	},
	get manual() {
		return state.manual;
	},
	get auto() {
		return state.auto;
	}
};

const flag = (on: boolean) => (on ? 'true' : 'false');

export async function setOfflineMode(on: boolean): Promise<void> {
	const before = state.manual;
	state.manual = on;
	try {
		await api.setSetting('offline_mode', flag(on));
	} catch (e) {
		state.manual = before;
		throw e;
	}
}

export async function setAutoOffline(on: boolean): Promise<void> {
	const before = state.auto;
	state.auto = on;
	try {
		await api.setSetting('auto_offline_mode', flag(on));
	} catch (e) {
		state.auto = before;
		throw e;
	}
}

/** Read the switches and follow the network. Returns the teardown. */
export function startOffline(): () => void {
	api
		.getSettings()
		.then((s) => {
			state.manual = s.offline_mode === 'true';
			state.auto = s.auto_offline_mode !== 'false';
		})
		.catch(() => {});
	const net = watchNetwork({
		set: (online) => (state.online = online),
		reach: () => api.networkReachable().catch(() => false),
		wait: (f) => {
			const id = setTimeout(f, DEBOUNCE_MS);
			return () => clearTimeout(id);
		},
		backOnline: () => void whenBackOnline(() => net.found())
	});
	const lost = () => net.lost();
	const found = () => void net.found();
	window.addEventListener('offline', lost);
	window.addEventListener('online', found);
	if (!navigator.onLine) lost();
	return () => {
		window.removeEventListener('offline', lost);
		window.removeEventListener('online', found);
	};
}
