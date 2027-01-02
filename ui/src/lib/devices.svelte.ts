// The user's other Aura devices as the UI sees them. Rust keeps the link and decides who is in
// charge (devicesync/); this holds the last picture it sent and words its notices.
import * as api from './api';
import type { DeviceSyncStatus, SyncNotice } from './api';
import { t } from './i18n.svelte';
import { refreshLocalPlaylists, toast } from './player.svelte';

export const devices = $state<{ status: DeviceSyncStatus | null }>({ status: null });

/** Every device in the room but this one. */
export const otherDevices = () =>
	devices.status?.devices.filter((d) => d.id !== devices.status?.deviceId) ?? [];

function say(n: SyncNotice): void {
	const device = ('device' in n && n.device) || t('devices.a_device');
	switch (n.kind) {
		case 'queue_sent':
			toast.success(t(n.next ? 'devices.queue_sent_next' : 'devices.queue_sent'));
			break;
		case 'no_answer':
			toast.error(t('devices.no_answer', { device }));
			break;
		case 'queue_not_sent':
			toast.error(t('devices.queue_not_sent', { device }));
			break;
		default:
			toast.error(t(`devices.${n.kind}`));
	}
}

export function initDevices(): () => void {
	const subs = [
		api.onDeviceSync((s) => (devices.status = s)),
		api.onDeviceSyncNotice(say),
		api.onPlaylistsSynced(refreshLocalPlaylists)
	];
	api.deviceSyncStatus()
		.then((s) => (devices.status ??= s))
		.catch(() => {});
	return () => subs.forEach((u) => u.then((f) => f()));
}
