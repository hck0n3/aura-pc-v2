// "Still listening?" after three hours of music (still_listening.rs), as a notice like any other.
// Rust owns the minute it waits: it takes the question back when that runs out, or when the music is
// started again.
import * as api from './api';
import { t } from './i18n.svelte';
import { toast, ui } from './player.svelte';

const WAITS_MS = 60_000;

function show(asking: boolean): void {
	const body = t('still_listening.body');
	if (!asking) {
		if (ui.toast?.msg === body) ui.toast = null;
		return;
	}
	const run = () => void api.answerStillListening(true).catch((e) => toast.error(String(e)));
	toast.info(body, { label: t('still_listening.yes'), run }, WAITS_MS);
}

/** Returns the teardown. */
export function startStillListening(): () => void {
	const un = api.onStillListening(show);
	// The page can load, or reload, with the question already up.
	api.stillListeningAsking().then((asking) => asking && show(true)).catch(() => {});
	return () => void un.then((stop) => stop());
}
