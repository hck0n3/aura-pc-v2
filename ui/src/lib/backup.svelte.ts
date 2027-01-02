// Copies of the library and settings (Rust `backup.rs`), and the half of them only this window can
// see: what the UI keeps in localStorage.
import { relaunch } from '@tauri-apps/plugin-process';
import * as api from './api';
import { t, type TranslationKey } from './i18n.svelte';
import { readWebPrefs } from './webprefs';

const CHECK_MS = 60 * 60 * 1000;

export function backupError(e: unknown): string {
	const key = `settings.backup.errors.${String(e ?? '')}` as TranslationKey;
	const text = t(key);
	return text === key ? t('settings.backup.errors.database') : text;
}

export const saveBackup = (path: string, choice: api.BackupChoice | null) =>
	api.backupSave(path, readWebPrefs(), choice);

/** Put a copy back, then start Aura again so that everything is read from it. */
export async function restoreBackup(path: string) {
	const { entries, keys } = await api.backupRestore(path, readWebPrefs());
	for (const k of keys) localStorage.removeItem(k);
	for (const [k, v] of Object.entries(entries)) localStorage.setItem(k, v);
	await relaunch();
}

/** The copy an update waits for. */
export const copyBeforeUpdate = () => api.backupBeforeUpdate(readWebPrefs());

export const autoBackup = (force = false) => api.backupAuto(readWebPrefs(), force);

/** Once, from the root layout: the automatic copy, whenever one is due. */
export function initBackup(): () => void {
	const check = () => autoBackup().catch(() => {});
	check();
	const timer = setInterval(check, CHECK_MS);
	return () => clearInterval(timer);
}
