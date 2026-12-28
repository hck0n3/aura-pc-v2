// Auto-update via Tauri's updater plugin. Checks a signed latest.json on GitHub Releases; the
// startup check is silent unless an update exists, the Settings check always reports a result.
// Only self-updates the AppImage build on Linux (Tauri limitation) — .deb, .rpm and distro packages
// update through their package manager, so they get a download link instead. See `canInstall`.
import { check, Update } from '@tauri-apps/plugin-updater';
import { relaunch } from '@tauri-apps/plugin-process';
import { toast } from './player.svelte';
import { t } from './i18n.svelte';
import { copyBeforeUpdate } from './backup.svelte';
import { friendlyNetError } from './neterr';
import { logUi } from './errlog';
import {
	canSelfUpdate,
	checkBetaUpdate,
	getSettings,
	notifyUpdate,
	openExternal,
	releaseNotes
} from './api';
import { newsItems, type NewsItem } from './newsitems';
import { followsBeta, isNewer, isPrerelease, quietCheckDue } from './version';
import { getVersion } from '@tauri-apps/api/app';
import { updatesConfigured } from './updatekey';

// Not `releases/latest`: that is never a beta, and `deps` until there is a stable release.
const RELEASES_URL = 'https://github.com/hck0n3/aura-pc-v2/releases';

/** How often the quiet check repeats while the app stays open. It is one small file. */
const QUIET_INTERVAL_MS = 15 * 60 * 1000;
/** How long a banner closed with ✕ stays away. */
const DISMISSED_MS = 24 * 60 * 60 * 1000;

/** `news` is what the version brings; empty for a rollback, whose notes are old. */
type Available = { version: string; rollback: boolean; news: NewsItem[] };

export const updateState = $state({
	// Set when Latest differs from this build. `rollback` is true when Latest is OLDER than this
	// build, which is what a pulled release looks like from the inside (see `look()`).
	available: null as Available | null,
	canInstall: true, // false on packaged Linux builds; always resolved before `available` is set
	checking: false, // Settings "Check for updates" is in flight
	installing: false, // downloading/installing the update
	copying: false, // saving the copy of the library that comes first
	// Set when that copy could not be saved: what goes on if the user says so (UpdateCopyDialog).
	copyFailed: null as { retry: () => void; anyway: () => void } | null,
	percent: null as number | null // how much of it is downloaded; null until the size is known
});

// The resolved handle to download; kept out of reactive state (it's not serializable/renderable).
let pending: Update | null = null;

const offer = (version: string, rollback: boolean, body = ''): Available => ({
	version,
	rollback,
	news: rollback ? [] : newsItems(body)
});

async function look(): Promise<boolean> {
	let u: Update | null;
	const current = await getVersion();
	const beta = followsBeta((await getSettings()).update_channel);
	try {
		if (beta) {
			// The beta pointer, through the same plugin: see `check_beta_update` in commands.rs.
			const meta = await checkBetaUpdate();
			u = meta && new Update(meta);
		} else {
			// `allowDowngrades` is the rollback lever. Without it the plugin compares
			// `remote > current`, so once a broken release installs itself there is no way back:
			// marking an older release Latest moves nobody, and the only fix is shipping another
			// release on top of the broken one. With it the plugin's own comparator becomes
			// `remote != current` (tauri-plugin-updater 2.10.1, `commands.rs`), so whatever release is
			// marked Latest is what every client converges on, newer or older. A rollback is
			// `gh release edit <good-tag> --latest`, plus demoting the pulled release to a prerelease
			// for the fallback below.
			//
			// It has to be armed in the release that might need rescuing, not the rescue: a build
			// without it never takes a downgrade, so this only protects releases from 1.0.0 on.
			//
			// What makes it safe is that nothing moves until the owner moves Latest, and the release
			// workflows only flip Latest once all three platforms are in its latest.json, so Latest is
			// always a complete, signed release. Once a client is on it, `remote != current` is false
			// and it stays put: no loop.
			//
			// Not on a prerelease build. That is someone who left the beta channel while on an RC, and
			// they stay on it until stable passes it (1.1.0 > 1.1.0-rc.2 in the plugin's semver)
			// instead of being offered a downgrade to the last release. A dev build after the version
			// bump is the other build ahead of Latest; it gets the rollback banner, which only costs a
			// banner in dev.
			u = await check({ allowDowngrades: !isPrerelease(current) });
		}
	} catch (e) {
		// The plugin resolves this platform's entry in latest.json BEFORE it compares versions, so a
		// release whose manifest is missing the entry (a CI leg failed, or is still running) makes
		// every check throw. The quiet check swallows that, which silently leaves the whole platform
		// with no update prompt until some later release fixes the manifest. v0.6.6 shipped without
		// `darwin-aarch64` and did exactly that to every Mac. So ask the releases API instead: it
		// doesn't read the manifest. Nothing signed is reachable for us to install, so the banner
		// can only offer the download page. If that call fails too (offline, rate-limited), its
		// error propagates and the check reports as failed, which it did.
		//
		// Any difference counts, like the main path above: `isNewer` here would refuse a rollback on
		// exactly the platforms whose manifest is broken. Note the releases API lists by creation
		// date, not by the Latest flag, so this only follows a rollback when the pulled release is
		// also demoted to a prerelease (which the `find` skips). It takes no prereleases
		// either, so an RC build only hears about a release that has passed it, the same rule as
		// `allowDowngrades` above.
		logUi('warn', `update manifest unusable, asking the releases API: ${String(e)}`);
		const release = (await releaseNotes()).find((r) => !r.prerelease);
		const latest = release?.version;
		if (!latest || latest === current) return false;
		if (isPrerelease(current) && !isNewer(latest, current)) return false;
		updateState.canInstall = false;
		updateState.available = offer(latest, isNewer(current, latest), release.body);
		return true;
	}
	if (u) {
		pending = u;
		// Before `available`, so the banner never renders with the wrong button for a frame. On the
		// (unlikely) IPC failure, fall back to the download link: it works everywhere, while
		// "Update now" on a packaged build does not.
		updateState.canInstall = await canSelfUpdate().catch(() => false);
		updateState.available = offer(u.version, isNewer(u.currentVersion, u.version), u.body);
		return true;
	}
	return false;
}

/** The line announcing an available version. A rollback worded as "Version 0.8.2 is available!"
 *  to someone on 1.0.0 reads as a bug, so it says what is actually happening. A beta says it is one. */
export function availableMessage(a: { version: string; rollback: boolean }): string {
	const beta = isPrerelease(a.version) ? 'settings.about.beta_available' : 'settings.about.update_available';
	return t(a.rollback ? 'settings.about.rollback_available' : beta, { version: a.version });
}

let quietAt = 0; // when the last quiet check began
let quietBusy = false;
let announced = ''; // the version the system notification was shown for
let dismissed = { version: '', at: 0 }; // what ✕ on the banner put away

/** Look for an update and show the banner if there is one, stay silent otherwise. With
 *  `update_banner` off the check is skipped entirely (no banner, no request), leaving Settings >
 *  About > Check for updates as the only way to find one. */
export async function checkForUpdatesQuiet() {
	if (quietBusy) return;
	quietBusy = true;
	quietAt = Date.now();
	try {
		if (!updatesConfigured()) return; // no signing key in this build yet: nothing to ask
		if (updateState.available) return; // one is already on screen; don't re-fetch behind it
		if ((await getSettings()).update_banner === 'false') return;
		if (!(await look())) return;
		// Assigned by `look`, which TypeScript's narrowing above can't see.
		const found = updateState.available as Available | null;
		if (!found) return;
		if (found.version === dismissed.version && Date.now() - dismissed.at < DISMISSED_MS) {
			updateState.available = null;
			return;
		}
		if (announced === found.version) return;
		announced = found.version;
		logUi('info', `update found: ${found.version}`);
		// The banner is no use to somebody whose Aura is playing from the tray.
		await notifyUpdate(availableMessage(found), t('settings.about.update_notice')).catch(() => {});
	} catch (e) {
		// Offline, or no endpoint: don't nag, the next check is minutes away. In the log, or an
		// install that never hears of an update leaves no trace of why.
		logUi('warn', `update check failed: ${String(e)}`);
	} finally {
		quietBusy = false;
	}
}

/** The banner's ✕. Without this the next check would bring it back within minutes. */
export function dismissUpdate() {
	if (updateState.available) dismissed = { version: updateState.available.version, at: Date.now() };
	updateState.available = null;
}

/** Check now and then for as long as the app is open, which can be days: ✕ hides to tray by default.
 *  It used to be every 6 hours, so a version published in between was only found by hand. The timer
 *  alone is not enough either, since a computer that slept through it wakes with the network still
 *  down, so coming back to the window or to the internet asks as well. */
export function startUpdateChecks(): () => void {
	const back = () => {
		if (document.visibilityState === 'visible' && quietCheckDue(quietAt, Date.now())) checkForUpdatesQuiet();
	};
	const online = () => checkForUpdatesQuiet();
	checkForUpdatesQuiet();
	const timer = setInterval(checkForUpdatesQuiet, QUIET_INTERVAL_MS);
	window.addEventListener('focus', back);
	window.addEventListener('online', online);
	document.addEventListener('visibilitychange', back);
	return () => {
		clearInterval(timer);
		window.removeEventListener('focus', back);
		window.removeEventListener('online', online);
		document.removeEventListener('visibilitychange', back);
	};
}

/** After the update channel changes: drop what the old channel offered and ask the new one. */
export async function recheckForUpdates() {
	pending = null;
	updateState.available = null;
	dismissed = { version: '', at: 0 };
	await checkForUpdatesQuiet();
}

/** From Settings: return the outcome so the modal can show it inline (a toast renders behind the
 *  dialog). `error` picks the Alert variant. */
export async function checkForUpdatesInteractive(): Promise<{ message: string; error: boolean }> {
	if (!updatesConfigured()) return { message: t('settings.about.updates_not_configured'), error: false };
	updateState.checking = true;
	try {
		if (await look()) return { message: availableMessage(updateState.available!), error: false };
		return { message: t('settings.about.up_to_date'), error: false };
	} catch (e) {
		// Rendered inline in the dialog rather than as a toast, so it misses the toast's own
		// network wording and has to ask for it here.
		const detail = friendlyNetError(String(e), t('errors.unreachable'));
		return { message: t('settings.about.update_check_failed', { error: detail }), error: true };
	} finally {
		updateState.checking = false;
	}
}

/** The install button's label. The Windows installer is over 300 MB, so it counts. */
export function installLabel(): string {
	if (updateState.copying) return t('settings.about.saving_copy');
	if (!updateState.installing) return t('settings.about.install_update');
	if (updateState.percent === null) return t('common.loading');
	if (updateState.percent >= 100) return t('settings.about.installing_update');
	return t('settings.about.downloading_update', { percent: String(updateState.percent) });
}

/** Trying a download again and again must not fill the folder with the same copy. */
const COPY_FRESH_MS = 10 * 60 * 1000;
let copiedAt = 0;

/** Every way to a new version starts here: a copy of the library, then `next`. One that can't be saved
 *  asks what to do instead of going on. */
async function afterCopy(next: () => void | Promise<void>) {
	if (updateState.copying) return;
	if (Date.now() - copiedAt < COPY_FRESH_MS) return next();
	updateState.copying = true;
	try {
		await copyBeforeUpdate();
		copiedAt = Date.now();
	} catch (e) {
		logUi('warn', `no copy before the update: ${String(e)}`);
		updateState.copyFailed = { retry: () => afterCopy(next), anyway: next };
		return;
	} finally {
		updateState.copying = false;
	}
	await next();
}

/** Send a packaged build to the releases page. Their package manager does the actual updating; all
 *  the app can do is say a new version exists and get out of the way. */
export function openDownloadPage() {
	const version = updateState.available?.version;
	return afterCopy(() =>
		openExternal(version ? `${RELEASES_URL}/tag/v${version}` : RELEASES_URL).catch((e) => toast.error(t('toasts.browser_failed', { error: String(e) })))
	);
}

/** Save a copy, download + install the pending update, then relaunch into the new version. */
export const installUpdate = () => afterCopy(install);

async function install() {
	if (!pending) return;
	updateState.installing = true;
	updateState.percent = null;
	try {
		// Re-read the manifest first. A banner can sit on screen for hours, and an installer replaced
		// in place since then no longer matches the signature it was offered with, so the plugin
		// refuses it (#436, 1.2.0's Windows swap). `look` swaps `pending` for the current one.
		if (!(await look())) {
			updateState.available = null;
			updateState.installing = false;
			return;
		}
		// The manifest went unusable and `look` fell back to the releases API: the banner now offers
		// the download page instead, and there is nothing signed to install.
		if (!updateState.canInstall) {
			updateState.installing = false;
			return;
		}
		let total = 0;
		let got = 0;
		await pending.downloadAndInstall((e) => {
			if (e.event === 'Started') total = e.data.contentLength ?? 0;
			else if (e.event === 'Progress') got += e.data.chunkLength;
			else got = total;
			if (total) updateState.percent = Math.min(100, Math.floor((got * 100) / total));
		});
		await relaunch();
	} catch (e) {
		toast.error(t('toasts.update_failed', { error: String(e) }));
		updateState.installing = false;
	}
}
