// Catalogs are plain JSON so translation tools can read and write them directly; see CONTRIBUTING.md.
// English is the source of truth and the only complete one: `t()` falls back to it per key, so a
// half-finished catalog renders English for what it is missing rather than a raw key.
import en from './en.json';

export type Translations = typeof en;

/** A catalog that has not been fully translated yet: every key optional, all the way down. */
type DeepPartial<T> = { [K in keyof T]?: T[K] extends object ? DeepPartial<T[K]> : T[K] };

export type LocaleId =
	| 'en'
	| 'es'
	| 'fr'
	| 'tr'
	| 'pt-PT'
	| 'pt-BR'
	| 'id'
	| 'ro'
	| 'ko'
	| 'ru'
	| 'uk'
	| 'zh-Hant'
	| 'pl'
	| 'de'
	| 'it'
	| 'ja'
	| 'vi'
	| 'zh-Hans'
	| 'ta'
	| 'hu'
	| 'ml'
	| 'cs'
	| 'sq'
	| 'et'
	| 'th'
	| 'bg';

export interface LocaleInfo {
	id: LocaleId;
	/** Shown in the language picker, in the language itself. */
	nativeLabel: string;
	/**
	 * The same language named in English, shown under the native name and searchable.
	 *
	 * Deliberately not a translatable key: somebody who landed in a script they cannot read needs a
	 * second name in Latin letters to find their way out, and translating it would take that away.
	 */
	englishLabel: string;
}

export const LOCALES: LocaleInfo[] = [
	{ id: 'en', nativeLabel: 'English', englishLabel: 'English' },
	{ id: 'bg', nativeLabel: 'Български', englishLabel: 'Bulgarian' },
	{ id: 'cs', nativeLabel: 'Čeština', englishLabel: 'Czech' },
	{ id: 'de', nativeLabel: 'Deutsch', englishLabel: 'German' },
	{ id: 'es', nativeLabel: 'Español', englishLabel: 'Spanish' },
	{ id: 'et', nativeLabel: 'Eesti', englishLabel: 'Estonian' },
	{ id: 'fr', nativeLabel: 'Français', englishLabel: 'French' },
	{ id: 'hu', nativeLabel: 'Magyar', englishLabel: 'Hungarian' },
	{ id: 'id', nativeLabel: 'Bahasa Indonesia', englishLabel: 'Indonesian' },
	{ id: 'it', nativeLabel: 'Italiano', englishLabel: 'Italian' },
	{ id: 'ja', nativeLabel: '日本語', englishLabel: 'Japanese' },
	{ id: 'ko', nativeLabel: '한국어', englishLabel: 'Korean' },
	{ id: 'ml', nativeLabel: 'മലയാളം', englishLabel: 'Malayalam' },
	{ id: 'pl', nativeLabel: 'Polski', englishLabel: 'Polish' },
	{ id: 'pt-BR', nativeLabel: 'Português (Brasil)', englishLabel: 'Portuguese (Brazil)' },
	{ id: 'pt-PT', nativeLabel: 'Português (Portugal)', englishLabel: 'Portuguese (Portugal)' },
	{ id: 'ro', nativeLabel: 'Română', englishLabel: 'Romanian' },
	{ id: 'ru', nativeLabel: 'Русский', englishLabel: 'Russian' },
	{ id: 'sq', nativeLabel: 'Shqip', englishLabel: 'Albanian' },
	{ id: 'ta', nativeLabel: 'தமிழ்', englishLabel: 'Tamil' },
	{ id: 'th', nativeLabel: 'ภาษาไทย', englishLabel: 'Thai' },
	{ id: 'tr', nativeLabel: 'Türkçe', englishLabel: 'Turkish' },
	{ id: 'uk', nativeLabel: 'Українська', englishLabel: 'Ukrainian' },
	{ id: 'vi', nativeLabel: 'Tiếng Việt', englishLabel: 'Vietnamese' },
	{ id: 'zh-Hans', nativeLabel: '简体中文', englishLabel: 'Chinese (Simplified)' },
	{ id: 'zh-Hant', nativeLabel: '繁體中文', englishLabel: 'Chinese (Traditional)' }
];

// Filenames are POSIX-style language codes (pt_BR), the ids here are BCP-47 (pt-BR) because that is
// what `navigator.language` reports. They differ on purpose; do not rename the files to match.
// The id is also what goes to YouTube as `hl`, so half the app's text depends on it (#274): a tag
// YouTube does not know answers 400 to every browse, not English. Adding a locale means checking
// its id against music.youtube.com, not just landing the catalog.
// Partial: only English is guaranteed complete, the rest are whatever has been translated so far.
export type Catalog = DeepPartial<Translations>;

// English comes with the app, because every other catalog falls back to it. The rest are a file each,
// read when a language is chosen: all of them together were 2.1 MB of script that every launch
// downloaded, parsed and ran before the first paint, for one language.
const files: Record<Exclude<LocaleId, 'en'>, () => Promise<{ default: Catalog }>> = {
	es: () => import('./es.json'),
	fr: () => import('./fr.json'),
	tr: () => import('./tr.json'),
	'pt-PT': () => import('./pt.json'),
	'pt-BR': () => import('./pt_BR.json'),
	id: () => import('./id.json'),
	ro: () => import('./ro.json'),
	ko: () => import('./ko.json'),
	ru: () => import('./ru.json'),
	uk: () => import('./uk.json'),
	'zh-Hant': () => import('./zh_Hant.json'),
	pl: () => import('./pl.json'),
	de: () => import('./de.json'),
	it: () => import('./it.json'),
	ja: () => import('./ja.json'),
	vi: () => import('./vi.json'),
	'zh-Hans': () => import('./zh_Hans.json'),
	ta: () => import('./ta.json'),
	hu: () => import('./hu.json'),
	ml: () => import('./ml.json'),
	cs: () => import('./cs.json'),
	sq: () => import('./sq.json'),
	et: () => import('./et.json'),
	th: () => import('./th.json'),
	bg: () => import('./bg.json')
};

export const loadCatalog = async (id: LocaleId): Promise<Catalog> =>
	id === 'en' ? en : (await files[id]()).default;

export { en };
