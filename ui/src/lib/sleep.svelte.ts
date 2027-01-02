import * as api from './api';

/** The sleep timer as Rust holds it. Rust does the stopping (it has to work from the tray); this is
 *  the picture of it. */
export const sleep = $state<{ timer: api.SleepTimer }>({ timer: { mode: 'off' } });

let started = false;

/** Follow the timer from here on. The first caller subscribes, for as long as the window lives. */
export function followSleepTimer() {
	if (started) return;
	started = true;
	let heard = false;
	api.onSleepTimer((s) => {
		heard = true;
		sleep.timer = s;
	});
	// It may have been set before this window was here to hear about it.
	api.getSleepTimer()
		.then((s) => {
			if (!heard) sleep.timer = s;
		})
		.catch(() => {});
}
