// UI language. localStorage is the source of truth, for the same reason the theme lives there: the
// first paint has to be in the right language, and an async read paints English and flips a frame
// later. Rust gets a copy too, because YouTube's own text is part of the language: see
// `pushLocaleToRust`.
import { setWebPref } from './webprefs';
import { browser } from '$app/environment';
import { invoke } from '@tauri-apps/api/core';
import { en, loadCatalog, LOCALES, type Catalog, type LocaleId, type Translations } from './locales';
import { coverage, pickLocale } from './langlist';

export type { LocaleId };

/** Every dot path through the catalog: `'nav.home' | 'player.play' | …`. */
type NestedKeyOf<ObjectType extends object> = {
	[Key in keyof ObjectType & (string | number)]: ObjectType[Key] extends object
		? `${Key}` | `${Key}.${NestedKeyOf<ObjectType[Key]>}`
		: `${Key}`;
}[keyof ObjectType & (string | number)];

export type TranslationKey = NestedKeyOf<Translations>;

const LOCALE_STORAGE_KEY = 'aura_locale';

/**
 * The saved language, else the system one if we have a catalog for it, else English.
 *
 * Read synchronously at module load, and its catalog is waited for before anything is drawn
 * (`localeReady`), so the first paint is already in the right language.
 */
function getInitialLocale(): LocaleId {
	if (!browser) return 'en'; // prerender pass: no window, and nothing it renders is kept
	const saved = localStorage.getItem(LOCALE_STORAGE_KEY);
	// Checked: localStorage is user-writable.
	if (saved && isLocale(saved)) return saved;
	const hit = pickLocale(
		LOCALES.map((l) => l.id),
		navigator.language ?? ''
	);
	return (hit as LocaleId) ?? 'en';
}

const isLocale = (id: string): id is LocaleId => LOCALES.some((l) => l.id === id);

let activeLocale = $state<LocaleId>(getInitialLocale());
/** The active language's words, by dot path as they are asked for: `t` runs thousands of times a page. */
let words = new Map<string, unknown>();
let catalog: Catalog = en;

function use(next: Catalog) {
	catalog = next;
	words = new Map();
}

/** The first language's catalog is in. The root layout's `load` waits for it. */
export const localeReady: Promise<void> = loadCatalog(activeLocale).then(use, () => {});

/**
 * Tell Rust which language to ask YouTube for (`hl`). Home shelf titles, the mood chips, playlist
 * subtitles and auto-playlist names are YouTube's strings, not ours, so a Korean UI on `hl=en` reads
 * half English (#274). Stored in SQLite there: the first home fetch of the next launch happens before
 * this module could push anything, so Rust has to already know.
 *
 * `initApp` reconciles the two at startup, for the launches where nobody touched this picker.
 */
export function pushLocaleToRust(locale: LocaleId): Promise<void> {
	return invoke<void>('set_setting', { key: 'locale', value: locale }).catch(() => {});
}

let picked = 0;
export async function setLocale(locale: LocaleId): Promise<void> {
	if (!isLocale(locale)) return;
	const turn = ++picked;
	const next = await loadCatalog(locale);
	if (turn !== picked) return; // another language was picked meanwhile
	use(next);
	activeLocale = locale;
	setWebPref(LOCALE_STORAGE_KEY, locale);
	return pushLocaleToRust(locale);
}

/** Reactive: every `t()` in the markup re-runs when this changes. */
export const currentLocale = {
	get id() {
		return activeLocale;
	}
};

function getNestedValue(obj: unknown, path: string): unknown {
	return path.split('.').reduce<unknown>((acc, part) => (acc as any)?.[part], obj);
}

function word(path: string): unknown {
	void activeLocale; // what makes `t` reactive
	let str = words.get(path);
	if (str === undefined && !words.has(path)) words.set(path, (str = getNestedValue(catalog, path)));
	return str;
}

/**
 * Translate a key, falling back to English for anything the active catalog is missing or blank.
 *
 * `key` is typed against the English catalog, so a typo or a key that was never added is a build
 * error rather than a literal `home.remove_shortcut` rendered in the UI.
 *
 *   t('nav.home')
 *   t('settings.about.version', { version: '0.5.5' })
 *
 * Exactly one of something reads the key's `_one` twin, where the language has it.
 */
export function t(key: TranslationKey, params?: Record<string, string | number>): string {
	let str: unknown;
	if (String(params?.count ?? params?.days) === '1')
		str = word(`${key}_one`);
	if (typeof str !== 'string' || str === '') str = word(key);
	// A translation tool writes an untranslated string as "", so empty counts as missing: a half-finished
	// catalog must render English, not a blank label.
	if (typeof str !== 'string' || str === '') str = getNestedValue(en, key);
	if (typeof str !== 'string') return key;
	if (!params) return str;
	return str.replace(/\{(\w+)\}/g, (_, k) => (params[k] !== undefined ? String(params[k]) : `{${k}}`));
}

/** The English string whatever the active language: the settings search matches it too. */
export function tEn(key: TranslationKey): string {
	const str = getNestedValue(en, key);
	return typeof str === 'string' ? str : key;
}

/**
 * How much of each catalog has actually been translated, 0..1, so the picker can say a language is
 * half English before someone picks it and finds out the hard way. Reads every catalog, so it is
 * asked for when the picker opens.
 */
export const readCoverage = async (): Promise<Partial<Record<LocaleId, number>>> =>
	Object.fromEntries(
		await Promise.all(
			LOCALES.map(async ({ id }) => [id, coverage(await loadCatalog(id), en)] as const)
		)
	);

export { LOCALES };
