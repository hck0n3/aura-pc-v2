// Downloads as the UI sees them (Rust: downloads.rs, which owns the queue). One store for the
// dialog, the Downloads page and the sidebar's progress pill.
import * as api from './api';
import type { Download, DownloadKind, SongItem } from './api';
import { t, type TranslationKey } from './i18n.svelte';
import { applyLocal, toast } from './player.svelte';

class Downloads {
	/** Newest first. */
	rows = $state.raw<Download[]>([]);
	/** Percent by `key`, for what is being made right now. */
	progress = $state<Record<string, number>>({});
	/** Playlists that download themselves. */
	auto = $state.raw<string[]>([]);

	byKey = $derived(new Map(this.rows.map((d) => [key(d.kind, d.videoId), d])));
	active = $derived(this.rows.filter((d) => d.status === 'queued' || d.status === 'running'));
	failed = $derived(this.rows.filter((d) => d.status === 'failed'));

	get(videoId: string, kind: DownloadKind): Download | undefined {
		return this.byKey.get(key(kind, videoId));
	}
	/** The song in whatever form there is, the finished one first. */
	any(videoId: string): Download | undefined {
		const forms = (['offline', 'mp3', 'video'] as const).flatMap((k) => this.get(videoId, k) ?? []);
		return forms.find((d) => d.status === 'done') ?? forms[0];
	}
	percent(d: Download): number {
		return this.progress[key(d.kind, d.videoId)] ?? d.progress;
	}
}

export const downloads = new Downloads();

const key = (kind: DownloadKind, videoId: string) => `${kind}:${videoId}`;

/** What the dialog is open on. `load` is there while a list's songs are still being fetched. */
export const downloadDialog = $state<{
	open: boolean;
	songs: SongItem[];
	title: string;
	/** The album or playlist it is, when it is one, and its cover. */
	listId?: string;
	thumbnail?: string;
	/** Set for a playlist: it can be told to download itself. */
	playlistId?: string;
	loading: boolean;
}>({ open: false, songs: [], title: '', loading: false });

/** A song that has something on YouTube behind it. */
export const downloadable = (s: SongItem) => !!s.video_id && !api.isLocalId(s.video_id);

/** The song is a music video, or YouTube pairs it with one. */
export const hasVideo = (s: SongItem) => !!s.is_video || !!s.counterpart;

export function openDownload(
	songs: SongItem[],
	title: string,
	listId?: string,
	playlistId?: string,
	thumbnail?: string
) {
	Object.assign(downloadDialog, {
		songs: songs.filter(downloadable),
		title,
		listId,
		playlistId,
		thumbnail,
		loading: false,
		open: true
	});
}

/**
 * The same for a list that isn't on screen whole: opens at once and fills in, all of its pages.
 * `first` is what the page already has.
 */
export async function openDownloadList(
	title: string,
	listId: string,
	playlistId: string | undefined,
	thumbnail: string | undefined,
	fetch: () => Promise<{ items: SongItem[]; continuation?: string }>
) {
	openDownload([], title, listId, playlistId, thumbnail);
	downloadDialog.loading = true;
	// Closed, or opened on something else, while the pages were coming in.
	const stale = () => !downloadDialog.open || downloadDialog.listId !== listId;
	try {
		let { items, continuation } = await fetch();
		while (continuation && !stale()) {
			const more = await api.getPlaylistMore(continuation);
			if (!more.items.length || more.continuation === continuation) break;
			items = [...items, ...more.items];
			continuation = more.continuation;
		}
		if (stale()) return;
		downloadDialog.songs = items.filter(downloadable);
		downloadDialog.loading = false;
	} catch (e) {
		if (stale()) return;
		downloadDialog.open = false;
		toast.error(String(e));
	}
}

/** Queue songs. A list keeps its music videos' sound only, like Aura on Android. */
export async function download(
	songs: SongItem[],
	kind: DownloadKind,
	list?: api.DownloadedList
) {
	try {
		const { added, already } = await api.downloadsAdd(songs, kind, songs.length === 1, list);
		if (songs.length === 1 && added) void api.noteSoftLike(songs[0].video_id, 'download');
		if (added === 1) toast(t('downloads.started_one'));
		else if (added) toast(t('downloads.started', { count: added }));
		else if (already) toast(t('downloads.already'));
	} catch (e) {
		toast.error(String(e));
	}
}

export async function removeDownloads(targets: { videoId: string; kind: DownloadKind }[]) {
	try {
		await api.downloadsRemove(targets.map(({ videoId, kind }) => ({ videoId, kind })));
	} catch (e) {
		toast.error(String(e));
	}
}

export async function setAutoDownload(playlistId: string, on: boolean) {
	const before = downloads.auto;
	downloads.auto = on ? [...before, playlistId] : before.filter((id) => id !== playlistId);
	try {
		await api.setAutoDownloadPlaylist(playlistId, on);
	} catch (e) {
		downloads.auto = before;
		toast.error(String(e));
	}
}

const REASONS: Record<string, TranslationKey> = {
	unavailable: 'downloads.error_unavailable',
	no_video: 'downloads.error_no_video',
	network: 'downloads.error_network',
	disk: 'downloads.error_disk',
	too_long: 'downloads.error_too_long'
};
export const failureReason = (d: Download) =>
	t(REASONS[d.error ?? ''] ?? 'downloads.error_failed');

// How the batch of exports under way has gone so far, for the one notice at its end.
let batch = { done: 0, failed: 0 };

function noteFinished(before: Download[], after: Download[]) {
	const running = (d?: Download) => d?.status === 'queued' || d?.status === 'running';
	const now = new Map(after.map((d) => [key(d.kind, d.videoId), d]));
	for (const d of before) {
		if (d.kind === 'offline' || !running(d)) continue;
		const status = now.get(key(d.kind, d.videoId))?.status;
		if (status === 'done') batch.done++;
		if (status === 'failed') batch.failed++;
	}
	if (after.some((d) => d.kind !== 'offline' && running(d))) return;
	const { done, failed } = batch;
	batch = { done: 0, failed: 0 };
	if (failed && done) toast(t('downloads.exported_partial', { done, failed }));
	else if (failed) toast.error(t('downloads.exported_none', { failed }));
	else if (done === 1) toast.success(t('downloads.exported_one'));
	else if (done) toast.success(t('downloads.exported', { count: done }));
}

let asking = false;
let askAgain = false;
/** One request at a time: a long batch announces a change per song. */
async function refresh() {
	if (asking) {
		askAgain = true;
		return;
	}
	asking = true;
	try {
		do {
			askAgain = false;
			const rows = await api.downloadsList();
			noteFinished(downloads.rows, rows);
			const live = new Set(
				rows.filter((d) => d.status === 'running').map((d) => key(d.kind, d.videoId))
			);
			for (const k in downloads.progress) if (!live.has(k)) delete downloads.progress[k];
			downloads.rows = rows;
		} while (askAgain);
	} catch {
		// The next change asks again.
	} finally {
		asking = false;
	}
}

/** Mounted once, by the dialog. */
export function initDownloads(): () => void {
	refresh();
	api
		.autoDownloadPlaylists()
		.then((ids) => (downloads.auto = ids))
		.catch(() => {});
	const listeners = [
		api.onDownloadsChanged(refresh),
		api.onLocalLibrary(applyLocal),
		api.onDownloadProgress((p) => (downloads.progress[key(p.kind, p.videoId)] = p.progress))
	];
	return () => listeners.forEach((l) => l.then((off) => off()));
}
