// The music in the user's OneDrive and Dropbox (Library's Cloud tab): what is connected, what is
// going on, and the songs. Rust does the work (`src-tauri/src/cloud/`) and says so with events.
import * as api from './api';
import { t, type TranslationKey } from './i18n.svelte';
import { toast } from './player.svelte';

export const CLOUD_NAMES: Record<api.CloudProvider, string> = {
	onedrive: 'OneDrive',
	dropbox: 'Dropbox'
};

export const cloud = $state({
	/** `null` until Rust has answered. */
	status: null as api.CloudStatus | null,
	songs: [] as api.SongItem[],
	albums: [] as api.BrowseItem[],
	artists: [] as api.BrowseItem[]
});

/** A rejection from a cloud command, in the user's language when it is one of ours. */
export function cloudError(e: unknown): string {
	const key = `cloud.errors.${String(e ?? '')}` as TranslationKey;
	const text = t(key);
	return text === key ? t('cloud.errors.other') : text;
}

export async function loadCloud() {
	try {
		cloud.status = await api.cloudStatus();
		const lib = await api.cloudLibrary();
		cloud.songs = lib.songs;
		cloud.albums = lib.albums;
		cloud.artists = lib.artists;
	} catch (e) {
		toast.error(cloudError(e));
	}
}

/** Sign in. Answers whether it worked; a sign-in the user called off says nothing. */
export async function connectCloud(provider: api.CloudProvider): Promise<boolean> {
	try {
		cloud.status = await api.cloudConnect(provider, {
			doneTitle: t('cloud.page_done_title'),
			doneBody: t('cloud.page_done_body'),
			failedTitle: t('cloud.page_failed_title'),
			failedBody: t('cloud.page_failed_body')
		});
		toast.success(t('cloud.connected_toast', { name: CLOUD_NAMES[provider] }));
		return true;
	} catch (e) {
		if (e !== 'cancelled') toast.error(cloudError(e));
		return false;
	}
}

export async function disconnectCloud(provider: api.CloudProvider) {
	try {
		cloud.status = await api.cloudDisconnect(provider);
		toast.success(t('cloud.disconnected_toast', { name: CLOUD_NAMES[provider] }));
		await loadCloud();
	} catch (e) {
		toast.error(cloudError(e));
	}
}

/** The user asked for this run, so its end is worth a word. */
let asked = false;

export async function syncCloud() {
	asked = true;
	await api.cloudSync().catch((e) => toast.error(cloudError(e)));
}

export async function setCloudFolders(provider: api.CloudProvider, folders: string[]) {
	asked = true;
	try {
		cloud.status = await api.cloudSetFolders(provider, folders);
	} catch (e) {
		toast.error(cloudError(e));
	}
}

/** Once, from the root layout. */
export function initCloud(): () => void {
	const listening = [
		api.onCloudStatus((s) => (cloud.status = s)),
		api.onCloudLibrary((outcome) => {
			if (outcome !== 'ok' && asked) toast.error(cloudError(outcome));
			else if (asked) toast.success(t('cloud.synced_toast'));
			asked = false;
			loadCloud();
		}),
		// A song that turned out to be gone from the cloud when it was played.
		api.onLocalChanged((removed) => {
			const gone = new Set(removed);
			cloud.songs = cloud.songs.filter((s) => !gone.has(s.video_id));
			cloud.albums = cloud.albums.filter((a) => !gone.has(a.id));
			cloud.artists = cloud.artists.filter((a) => !gone.has(a.id));
		})
	];
	return () => listening.forEach((l) => l.then((stop) => stop()));
}
