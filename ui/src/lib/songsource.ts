import type { SongSource } from './api';
import { t } from './i18n.svelte';

/** "Cloud", "On this computer" or "Streaming", and whether Aura keeps a downloaded copy of it. */
export const sourceText = (source: SongSource, downloaded = false) =>
	t(`source.${source}`) + (downloaded ? ` · ${t('source.downloaded')}` : '');
