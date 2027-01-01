<script lang="ts">
	import { tick, untrack, onDestroy, type Snippet } from 'svelte';
	import { open as openPath, save } from '@tauri-apps/plugin-dialog';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		Settings02Icon,
		PaintBoardIcon,
		PlayCircleIcon,
		ComputerPhoneSyncIcon,
		Database02Icon,
		InformationCircleIcon,
		KeyboardIcon,
		LastFmIcon,
		Globe02Icon,
		ArrowDown01Icon,
		Alert02Icon,
		LinkSquare02Icon,
		Search01Icon,
		ArrowRight01Icon
	} from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import { Input } from '$lib/components/ui/input';
	import { Switch } from '$lib/components/ui/switch';
	import { Slider } from '$lib/components/ui/slider';
	import { Alert, AlertDescription } from '$lib/components/ui/alert';
	import * as Dialog from '$lib/components/ui/dialog';
	import * as Popover from '$lib/components/ui/popover';
	import * as Select from '$lib/components/ui/select';
	import { HELP_COMBO, IS_MAC } from '$lib/shortcuts';
	import { copyText } from '$lib/clipboard';
	import { appearance, setAppearance } from '$lib/theme.svelte';
	import * as api from '$lib/api';
	import { SUPPORT_EMAIL, supportMail } from '$lib/supportmail';
	import { offline, setAutoOffline, setOfflineMode } from '$lib/offline.svelte';
	import { license } from '$lib/license.svelte';
	import HiddenList from './HiddenList.svelte';
	import { karaokeAvailability, karaokeConsent, karaokeModels, karaokeSelection, cancelKaraokeModelDownload, clearSearches, personal, deleteKaraokeModel, playback, prefs, refreshLanguage, setAutoplay, setDj, setQueueLocked, ui, toast, setKaraokeDevice, applyKaraokeStatus, chooseKaraokeModel, refreshKaraokeModels } from '$lib/player.svelte';
	import { win } from '$lib/win.svelte';
	import AppearanceSettings from '$lib/components/AppearanceSettings.svelte';
	import BackupSettings from '$lib/components/BackupSettings.svelte';
	import DevicesSettings from '$lib/components/DevicesSettings.svelte';
	import Changelog from '$lib/components/Changelog.svelte';
	import NewsList from '$lib/components/NewsList.svelte';
	import ExperimentalBadge from '$lib/components/ExperimentalBadge.svelte';
	import { KARAOKE_TIERS, tierMB } from '$lib/karaoke-tiers';
	import GuestNotice from './GuestNotice.svelte';
	import ScrobbleSettings from '$lib/components/ScrobbleSettings.svelte';
	import {
		updateState,
		availableMessage,
		checkForUpdatesInteractive,
		installLabel,
		installUpdate,
		openDownloadPage,
		recheckForUpdates
	} from '$lib/updater.svelte';
	import { followsBeta } from '$lib/version';
	import { getVersion } from '@tauri-apps/api/app';
	import { isGuest } from '$lib/guest';
	import { t, tEn, setLocale, currentLocale, LOCALES, type TranslationKey } from '$lib/i18n.svelte';
	import { SETTINGS, indexSettings, type SettingEntry, type SettingsTab } from '$lib/settings-search';
	import { match } from '$lib/localsearch';
	import { HOTKEY_ACTIONS } from '$lib/hotkeys.svelte';
	import GlobalHotkeysSettings from '$lib/components/GlobalHotkeysSettings.svelte';
	import LyricsSourcesSettings from '$lib/components/LyricsSourcesSettings.svelte';
	import EnhancedLyricsSettings from '$lib/components/EnhancedLyricsSettings.svelte';
	import LanguagePicker from '$lib/components/LanguagePicker.svelte';

	type TabId = SettingsTab;
	const TABS = $derived<{ id: TabId; label: string; hint: string; icon: typeof Settings02Icon }[]>([
		{ id: 'general', label: t('settings.tabs.general'), hint: t('settings.tabs.general_hint'), icon: Settings02Icon },
		{ id: 'themes', label: t('settings.tabs.themes'), hint: t('settings.tabs.themes_hint'), icon: PaintBoardIcon },
		{ id: 'playback', label: t('settings.tabs.playback'), hint: t('settings.tabs.playback_hint'), icon: PlayCircleIcon },
		{ id: 'hotkeys', label: t('settings.tabs.hotkeys'), hint: t('settings.tabs.hotkeys_hint'), icon: KeyboardIcon },
		{ id: 'scrobbling', label: t('settings.tabs.scrobbling'), hint: t('settings.tabs.scrobbling_hint'), icon: LastFmIcon },
		{ id: 'devices', label: t('settings.tabs.devices'), hint: t('settings.tabs.devices_hint'), icon: ComputerPhoneSyncIcon },
		{ id: 'data', label: t('settings.tabs.data'), hint: t('settings.tabs.data_hint'), icon: Database02Icon },
		{ id: 'about', label: t('settings.tabs.about'), hint: t('settings.tabs.about_hint'), icon: InformationCircleIcon }
	]);

	// Shared shapes for the settings rows. Kept as strings so the markup below stays readable and
	// every group looks identical without a wrapper component per row.
	const GROUP = 'mb-7 last:mb-1';
	const LABEL =
		'mb-2 px-1 text-[11px] font-semibold uppercase tracking-[0.08em] text-muted-foreground';
	const CARD = 'divide-y divide-border/60 overflow-hidden rounded-xl border bg-card';

	let tab = $state<TabId>('general');
	const currentTab = $derived(TABS.find((tb) => tb.id === tab) ?? TABS[0]);
	const shortcutsHint = $derived(t('settings.general.shortcuts_hint').split('{key}'));
	const currentLocaleLabel = $derived(
		LOCALES.find((l) => l.id === currentLocale.id)?.nativeLabel ?? currentLocale.id
	);
	let langOpen = $state(false);
	let settings = $state<Record<string, string>>({});
	let clients = $state<string[]>([]);
	let proxyInput = $state('');
	const QUEUE_FOCUS = [
		{ value: 'FAMILIAR', label: 'hidden.focus.familiar' },
		{ value: 'BALANCED', label: 'hidden.focus.balanced' },
		{ value: 'DISCOVER', label: 'hidden.focus.discover' }
	] as const;
	const queueFocus = $derived(
		QUEUE_FOCUS.find((f) => f.value === settings.queue_focus)?.value ?? 'BALANCED'
	);
	const CLOSE_ACTIONS = [
		{ value: 'ask', label: 'settings.general.close_ask' },
		{ value: 'minimize', label: 'closing.minimize' },
		{ value: 'quit', label: 'closing.quit' }
	] as const;
	const closeAction = $derived(
		CLOSE_ACTIONS.find((a) => a.value === settings.close_action)?.value ?? 'ask'
	);
	let loaded = $state(false);
	let clearing = $state(false);
	let version = $state('');
	getVersion().then((v) => (version = v));

	const openSource = async (file?: string) => {
		const url = await api.sourceUrl();
		const at = url.includes('/tree/') ? url : `${url}/tree/main`;
		await api.openExternal(file ? `${at}/${file}` : url);
	};
	// Result of the last "Check for updates" click — shown inline (a toast renders behind the modal).
	let updateResult = $state<{ message: string; error: boolean } | null>(null);

	// (Re)load whenever the modal opens, so it reflects the current persisted values. Also clear the
	// stale update-check result so re-opening the modal doesn't show it until pressed again.
	// untrack: opening the modal is the only thing that should run it.
	$effect(() => {
		if (!ui.settingsOpen) return;
		untrack(() => {
			query = '';
			// Opened on a section from elsewhere (the lyrics source picker): its tab, scrolled to it
			// once the tab has rendered. The Last.fm menu and "Edit scrobble" open a whole tab.
			if (ui.settingsFocus === 'scrobbling') {
				tab = ui.settingsFocus;
				ui.settingsFocus = null;
				load();
				loadKaraoke();
			} else if (ui.settingsFocus) {
				tab = 'playback';
				const id = `settings-${ui.settingsFocus}`;
				ui.settingsFocus = null;
				load().then(tick).then(() => {
					document.getElementById(id)?.scrollIntoView({ block: 'start', behavior: 'smooth' });
				});
				loadKaraoke();
			} else {
				load();
				loadKaraoke();
			}
			updateResult = null;
		});
	});

	async function checkUpdates() {
		updateResult = await checkForUpdatesInteractive();
	}

	// Diagnostics. Toasts render behind this modal, so the buttons report on themselves.
	let diagState = $state<'idle' | 'busy' | 'copied' | 'saved'>('idle');
	let diagError = $state('');

	function flash(kind: 'copied' | 'saved') {
		diagState = kind;
		setTimeout(() => (diagState = 'idle'), 2500);
	}

	async function copyDiagnostics() {
		diagError = '';
		diagState = 'busy';
		try {
			await copyText(await api.diagnostics());
			flash('copied');
		} catch (e) {
			diagState = 'idle';
			diagError = String(e);
		}
	}

	async function saveDiagnostics() {
		diagError = '';
		try {
			const path = await save({
				defaultPath: `aura-diagnostics-${new Date().toISOString().slice(0, 10)}.txt`,
				filters: [{ name: 'Text', extensions: ['txt'] }]
			});
			if (!path) return;
			diagState = 'busy';
			await api.saveDiagnostics(path);
			flash('saved');
		} catch (e) {
			diagState = 'idle';
			diagError = String(e);
		}
	}

	async function openBugForm() {
		diagError = '';
		try {
			// GitHub's prefill only reaches `input` and `textarea` fields, so the "Which system?"
			// dropdown stays the user's one click and everything the app knows goes in `system`.
			const system = await api.diagnosticsSummary();
			const q = new URLSearchParams({
				template: 'bug_report.yml',
				version,
				system
			});
			await api.openExternal(`https://github.com/hck0n3/aura-pc-v2/issues/new?${q}`);
		} catch (e) {
			diagError = String(e);
		}
	}

	// Microsoft's permalink for the latest x64 VC++ runtime (karaoke's ONNX Runtime needs >= 14.44).
	// Credit for the vocal-removal model, as the UVR README asks.
	const UVR_URL = 'https://github.com/Anjok07/ultimatevocalremovergui';

	let karaokeCacheLimit = $state(2048);
	let karaokeCacheBytes = $state(0);
	let clearCacheConfirm = $state(false);
	let clearCacheTimeout: ReturnType<typeof setTimeout> | null = null;

	function formatCacheSize(bytes: number): string {
		if (bytes < 1024) return '0 KB';
		const kb = bytes / 1024;
		if (kb < 1024) return `${kb.toFixed(1)} KB`;
		const mb = kb / 1024;
		if (mb < 1024) return `${mb.toFixed(1)} MB`;
		const gb = mb / 1024;
		return `${gb.toFixed(1)} GB`;
	}

	// Disk use by kind (#705), measured whenever the Data & storage tab shows and after a clear.
	let usage = $state<api.StorageUsage | null>(null);
	const STORAGE = [
		{ id: 'library', color: 'var(--storage-1)', hint: 'settings.data.library_hint' },
		{ id: 'audio', color: 'var(--storage-2)', hint: 'settings.data.audio_hint' },
		{ id: 'karaoke', color: 'var(--storage-3)', hint: 'karaoke.settings.cache_used_desc' },
		{ id: 'models', color: 'var(--storage-4)', hint: 'settings.data.models_hint' },
		{ id: 'web', color: 'var(--storage-5)', hint: 'settings.data.web_hint' },
		{ id: 'other', color: 'var(--muted-foreground)', hint: 'settings.data.other_hint' }
	] as const;
	const usageTotal = $derived(usage ? Object.values(usage).reduce((a, b) => a + b, 0) : 0);

	async function loadStorage() {
		try {
			usage = await api.storageUsage();
		} catch (e) {
			console.warn(e);
		}
	}

	$effect(() => {
		if (ui.settingsOpen && tab === 'data') untrack(loadStorage);
	});

	// Models are removed one by one in Playback > Karaoke, so the storage row links there.
	function showKaraokeSettings() {
		tab = 'playback';
		tick().then(() => {
			document.getElementById('settings-karaoke')?.scrollIntoView({ block: 'start', behavior: 'smooth' });
		});
	}

	async function clearKaraokeCache() {
		if (!clearCacheConfirm) {
			clearCacheConfirm = true;
			if (clearCacheTimeout) clearTimeout(clearCacheTimeout);
			clearCacheTimeout = setTimeout(() => {
				clearCacheConfirm = false;
			}, 3000);
			return;
		}
		if (clearCacheTimeout) clearTimeout(clearCacheTimeout);
		clearCacheConfirm = false;
		try {
			await api.karaokeClearCache();
			if (tab === 'data') loadStorage();
			const status = await api.karaokeEngineStatus();
			karaokeCacheBytes = status.cacheBytes;
			toast.success(t('karaoke.settings.cleared'));
		} catch (e) {
			toast.error(String(e));
		}
	}

	const karaokeCacheOptions = $derived.by(() => {
		const base = [
			{ value: '1024', label: '1 GB' },
			{ value: '2048', label: '2 GB' },
			{ value: '5120', label: '5 GB' },
			{ value: '10240', label: '10 GB' }
		];
		const curStr = String(karaokeCacheLimit);
		if (!base.some((o) => o.value === curStr)) {
			return [
				...base,
				{ value: curStr, label: t('karaoke.settings.cache_custom', { n: karaokeCacheLimit }) }
			];
		}
		return base;
	});

	onDestroy(() => {
		if (clearCacheTimeout) clearTimeout(clearCacheTimeout);
	});

	async function setKaraokeCacheLimit(valStr: string) {
		const val = Number(valStr);
		const prev = karaokeCacheLimit;
		karaokeCacheLimit = val;
		try {
			const res = await api.karaokeSetCacheLimitMb(val);
			karaokeCacheLimit = res;
			try {
				const status = await api.karaokeEngineStatus();
				karaokeCacheBytes = status.cacheBytes;
			} catch (e) {
				console.warn(e);
			}
		} catch (e) {
			karaokeCacheLimit = prev;
			toast.error(String(e));
		}
	}

	let deleteConfirmModel = $state<api.KaraokeModelId | null>(null);

	const karaokeModelOptions = $derived(
		KARAOKE_TIERS.map((tier) => {
			const name = t(`karaoke.settings.model_${tier.key}`);
			const size = tierMB(tier.id);
			return {
				value: tier.id,
				label: size ? `${name} (${size})` : name,
				desc: t(`karaoke.settings.model_${tier.key}_desc`)
			};
		})
	);

	const karaokeDeviceOptions = $derived([
		...(karaokeAvailability.autoSupported
			? [{ value: 'auto' as api.KaraokeDevice, label: t('karaoke.settings.device_auto') }]
			: []),
		{ value: 'cpu' as api.KaraokeDevice, label: t('karaoke.settings.device_cpu') },
		...(karaokeAvailability.gpuSupported
			? [{ value: 'gpu' as api.KaraokeDevice, label: t('karaoke.settings.device_gpu') }]
			: [])
	]);

	function setKaraokeModel(val: string) {
		deleteConfirmModel = null;
		void chooseKaraokeModel(val as api.KaraokeModelId);
	}

	async function loadKaraoke() {
		try {
			const sel = await api.karaokeModelGet();
			if (sel) karaokeSelection.model = sel;
			const [, limitRes, statusRes] = await Promise.allSettled([
				refreshKaraokeModels(),
				api.karaokeCacheLimitMb(),
				api.karaokeEngineStatus()
			]);
			if (limitRes.status === 'fulfilled') {
				karaokeCacheLimit = limitRes.value;
			}
			if (statusRes.status === 'fulfilled') {
				const s = statusRes.value;
				karaokeCacheBytes = s.cacheBytes;
				applyKaraokeStatus(s);
				if (s.model) karaokeSelection.model = s.model;
			}
		} catch (e) {
			console.warn(e);
		}
	}

	async function load() {
		try {
			const [s, c] = await Promise.all([
				api.getSettings(),
				api.getStreamClients()
			]);
			settings = s;
			clients = c;
			proxyInput = s.proxy ?? '';
		} catch (e) {
			toast.error(String(e));
		}
		loaded = true;
	}

	const quality = $derived(prefs.dataSaver ? 'LOW' : (settings.quality ?? 'HIGH'));
	const historyOn = $derived(settings.enable_history !== 'false');
	// Off unless turned on: every song plays exactly as it was mastered (#298, #300).
	const normalizeOn = $derived(settings.normalize_volume === 'true');
	const androidSoundOn = $derived(settings.android_sound === 'true');
	// On by default (`FACTORY` in db.rs, like the others below that `getSettings` always answers).
	// Experimental, and it runs a second decoder while tracks overlap.
	const crossfadeOn = $derived(settings.crossfade === 'true');
	// On by itself it mixes every change, with crossfade's length. The player bar has the same switch.
	const djOn = $derived(prefs.dj !== 'off');
	// A room carries one track and one position, so an overlap cannot be synced: the backend
	// suspends the fade for as long as we are in one (`AppState::apply_crossfade`). Say so here,
	// or it reads as crossfade quietly breaking.
	// Clamped like the player clamps it (`set_crossfade`), so a stored value from anywhere but this
	// slider cannot show a number the audio will not use.
	const crossfadeSecs = $derived.by(() => {
		const secs = Number(settings.crossfade_secs ?? '8');
		return Number.isFinite(secs) ? Math.min(10, Math.max(1, secs)) : 8;
	});
	const hideVideosOn = $derived(settings.hide_videos === 'true');
	const preferWordsOn = $derived(settings.lyrics_prefer_words === 'true');
	// On by default. Same test in `player.svelte.ts`, which hydrates `prefs` at launch.
	const musicVideosOn = $derived(settings.music_videos === 'true');
	// On by default, and only offered with music videos on: album songs that have a video start as
	// it, with the song on the Song/Video switch (#442, #464). Rust reads it in `get_album`.
	const videosFirstOn = $derived(settings.videos_first !== 'false');
	// On by default, and only offered with music videos on: it costs real GPU time on every frame.
	const ambientOn = $derived(settings.ambient_light === 'true');
	const animatedCoversOn = $derived(settings.animated_covers !== 'false');
	const sponsorblockOn = $derived(settings.sponsorblock !== 'false');
	const preventDuplicatesOn = $derived(settings.prevent_duplicates === 'true');
	// On by default: pause when other apps play media.
	const autoPauseOn = $derived(settings.auto_pause_other_audio === 'true');
	// Off by default: shuffle applies to the queue it was turned on for (issue #117).
	const stickyShuffleOn = $derived(settings.sticky_shuffle === 'true');
	// Off by default: shuffle keeps what was added with Add to queue behind the playlist (#369).
	const shuffleWholeOn = $derived(settings.shuffle_whole_queue === 'true');
	const updateBannerOn = $derived(settings.update_banner !== 'false');
	const betaOn = $derived(followsBeta(settings.update_channel));
	const trackNotificationsOn = $derived(settings.track_notifications === 'true');
	const trackNotificationsFocusedOn = $derived(settings.track_notifications_focused === 'true');
	const playOnStartOn = $derived(settings.play_on_start === 'true');
	const autostartOn = $derived(settings.autostart === 'true');
	const startMinimizedOn = $derived(settings.start_minimized === 'true');
	// `native_chrome` is read-only and platform-derived (commands.rs). `overlay` is macOS, where the
	// traffic lights are fixed at window creation and there is nothing to offer the user (#65).
	const systemTitlebarOn = $derived(settings.native_chrome !== 'off');
	const systemTitlebarFixed = $derived(settings.native_chrome === 'overlay');
	const disabled = $derived(
		new Set(
			(settings.disabled_stream_clients ?? '')
				.split(',')
				.map((s) => s.trim())
				.filter(Boolean)
		)
	);

	// Settings search (#624): a query swaps the tab's content for the rows that match it, and picking
	// one opens its tab on that row.
	let query = $state('');
	let searchInput = $state<HTMLInputElement | null>(null);
	let pane: HTMLElement | undefined;
	const searching = $derived(query.trim() !== '');
	const firstTerm = $derived(query.trim().toLowerCase().split(/\s+/)[0]);
	const HOTKEY_SECTIONS = {
		playback: 'settings.hotkeys.section_playback',
		audio: 'settings.hotkeys.section_audio',
		library: 'settings.hotkeys.section_library',
		window: 'settings.hotkeys.section_window'
	} as const;
	// Rows this machine never shows, the same tests as the markup below.
	const unavailable = $derived(
		new Set<string>([
			...(IS_MAC ? ['settings.playback.auto_pause_other_audio'] : []),
			...(prefs.djPro ? [] : ['settings.playback.dj_pro']),
			...(systemTitlebarFixed ? ['settings.general.system_titlebar'] : []),
			...(karaokeAvailability.gpuSupported ? [] : ['karaoke.settings.device'])
		])
	);
	const searchIndex = $derived(
		indexSettings(
			[
				...SETTINGS,
				...HOTKEY_ACTIONS.map(
					(a): SettingEntry => ({
						tab: 'hotkeys',
						section: HOTKEY_SECTIONS[a.section],
						title: a.titleKey,
						desc: a.hintKey,
						under: 'settings.hotkeys.enable'
					})
				)
			].filter((e) => TABS.some((tb) => tb.id === e.tab) && !unavailable.has(e.title)),
			t,
			tEn
		)
	);
	// Grouped by tab in the order of each tab's best hit, so the top row is the one Enter opens.
	const results = $derived.by(() => {
		const groups: { tab: (typeof TABS)[number]; rows: SettingEntry[] }[] = [];
		for (const e of match(searchIndex, query)) {
			let g = groups.find((x) => x.tab.id === e.tab);
			if (!g) groups.push((g = { tab: TABS.find((tb) => tb.id === e.tab)!, rows: [] }));
			g.rows.push(e);
		}
		return groups;
	});

	/** The row titled `key` in the tab on screen, found by its text: every row snippet marks itself. */
	function findRow(key: TranslationKey): HTMLElement | null {
		if (!pane) return null;
		const text = t(key);
		const walk = document.createTreeWalker(pane, NodeFilter.SHOW_TEXT);
		for (let n = walk.nextNode(); n; n = walk.nextNode()) {
			if (n.nodeValue?.trim() !== text) continue;
			const row = n.parentElement?.closest<HTMLElement>('[data-setting-row]');
			if (row) return row;
		}
		return null;
	}

	// A row behind a switch that is off lands on the switch. One colour fade on one element, so
	// nothing the scrolling-list rules object to. The accent is resolved first: a var() inside a
	// Web Animations keyframe is not something to count on in every engine here.
	async function openResult(e: SettingEntry) {
		query = '';
		tab = e.tab;
		await tick();
		const row = findRow(e.title) ?? (e.under ? findRow(e.under) : null);
		if (!row) return;
		row.scrollIntoView({ block: 'center', behavior: 'smooth' });
		const accent = getComputedStyle(row).getPropertyValue('--primary').trim();
		const lit = {
			backgroundColor: `color-mix(in oklab, ${accent} 16%, transparent)`,
			boxShadow: `inset 0 0 0 1px ${accent}`
		};
		row.animate(
			[lit, { ...lit, offset: 0.55 }, { backgroundColor: 'transparent', boxShadow: 'inset 0 0 0 1px transparent' }],
			{ duration: 1800, easing: 'ease-out' }
		);
	}

	function onSearchKey(e: KeyboardEvent) {
		const top = results[0]?.rows[0];
		if (e.key === 'Enter' && top) {
			e.preventDefault();
			openResult(top);
		}
	}

	// "/" puts the cursor in the search, as on most sites. Not Ctrl+F: that is next track here.
	function onDialogKey(e: KeyboardEvent) {
		if (e.key !== '/' || e.ctrlKey || e.metaKey || e.altKey) return;
		if ((e.target as HTMLElement).closest('input, textarea, [contenteditable]')) return;
		e.preventDefault();
		searchInput?.focus();
	}

	const QUALITIES = [
		{ id: 'LOW', key: 'settings.playback.quality_low' },
		{ id: 'AUTO', key: 'settings.playback.quality_auto' },
		{ id: 'HIGH', key: 'settings.playback.quality_high' }
	] as const;

	async function setQuality(q: string) {
		settings.quality = q;
		await api.setSetting('quality', q);
		// Cached URLs are keyed by video only, so clear them to apply the new quality everywhere.
		await api.clearCaches();
		toast.success(t('toasts.quality_updated'));
	}

	async function setHistory(on: boolean) {
		settings.enable_history = on ? 'true' : 'false';
		await api.setSetting('enable_history', settings.enable_history);
	}

	// Rust retunes the track that's already playing, so the difference is audible immediately.
	async function setNormalize(on: boolean) {
		settings.normalize_volume = on ? 'true' : 'false';
		await api.setSetting('normalize_volume', settings.normalize_volume);
	}

	// Heard at once, on the song that is playing. Rust refuses it when this libmpv has no way to.
	async function setAndroidSound(on: boolean) {
		settings.android_sound = on ? 'true' : 'false';
		try {
			await api.setSetting('android_sound', settings.android_sound);
		} catch (e) {
			settings.android_sound = on ? 'false' : 'true';
			toast.error(String(e));
		}
	}

	async function setCrossfade(on: boolean) {
		settings.crossfade = on ? 'true' : 'false';
		await api.setSetting('crossfade', settings.crossfade);
	}

	async function setCrossfadeSecs(secs: number) {
		settings.crossfade_secs = String(secs);
		await api.setSetting('crossfade_secs', settings.crossfade_secs);
	}

	// Also lands in `prefs`, which is where the player view reads it: the switch has to take effect
	// on the track that's already playing, not on the next launch.
	async function setMusicVideos(on: boolean) {
		settings.music_videos = on ? 'true' : 'false';
		prefs.musicVideos = on;
		await api.setSetting('music_videos', settings.music_videos);
	}

	async function setVideosFirst(on: boolean) {
		settings.videos_first = on ? 'true' : 'false';
		await api.setSetting('videos_first', settings.videos_first);
	}

	// `prefs` after the write: on Linux the write is also what turns WebGL on for the glow.
	async function setAmbient(on: boolean) {
		settings.ambient_light = on ? 'true' : 'false';
		await api.setSetting('ambient_light', settings.ambient_light);
		prefs.ambient = on;
	}

	async function setAnimatedCovers(on: boolean) {
		settings.animated_covers = on ? 'true' : 'false';
		prefs.animatedCovers = on;
		await api.setSetting('animated_covers', settings.animated_covers);
	}

	async function setSponsorblock(on: boolean) {
		settings.sponsorblock = on ? 'true' : 'false';
		await api.setSetting('sponsorblock', settings.sponsorblock);
	}

	async function setPreferWords(on: boolean) {
		settings.lyrics_prefer_words = on ? 'true' : 'false';
		await api.setSetting('lyrics_prefer_words', settings.lyrics_prefer_words);
	}

	async function setHideVideos(on: boolean) {
		settings.hide_videos = on ? 'true' : 'false';
		await api.setSetting('hide_videos', settings.hide_videos);
	}

	async function setPreventDuplicates(on: boolean) {
		settings.prevent_duplicates = on ? 'true' : 'false';
		await api.setSetting('prevent_duplicates', settings.prevent_duplicates);
	}

	let downloadFolder = $state('');
	$effect(() => {
		if (!ui.settingsOpen || tab !== 'data') return;
		api.downloadFolder().then((f) => (downloadFolder = f)).catch(() => {});
	});
	async function pickDownloadFolder() {
		const picked = await openPath({ directory: true, multiple: false, defaultPath: downloadFolder });
		if (typeof picked !== 'string') return;
		await api.setSetting('download_folder', picked);
		downloadFolder = picked;
	}
	async function setDownloadOption(key: 'download_subfolders' | 'download_on_like', on: boolean) {
		settings[key] = on ? 'true' : 'false';
		await api.setSetting(key, settings[key]);
	}

	async function setAutoPause(on: boolean) {
		settings.auto_pause_other_audio = on ? 'true' : 'false';
		await api.setSetting('auto_pause_other_audio', settings.auto_pause_other_audio);
	}

	let searches = $state<'cleared' | null>(null);
	let forgot = $state(false);
	async function setSearchPaused(on: boolean) {
		prefs.searchPaused = on;
		await api.setSetting('pause_search_history', on ? 'true' : 'false');
	}

	async function setDataSaver(on: boolean) {
		prefs.dataSaver = on;
		await api.setSetting('data_saver', on ? 'true' : 'false');
		// As a change of quality: the addresses kept are the other quality's.
		await api.clearCaches();
	}

	async function writeUs(about: 'bug' | 'idea') {
		diagError = '';
		try {
			const body = `${t(`settings.about.mail_${about}_body`)}\n\n\n\n${await api.diagnosticsSummary()}`;
			await api.openExternal(supportMail(t(`settings.about.mail_${about}`), body, version));
		} catch (e) {
			diagError = String(e);
		}
	}

	let services = $state<api.ServiceStatus[] | null>(null);
	let checking = $state(false);
	async function checkServices() {
		checking = true;
		services = await api.serviceStatus().catch(() => null);
		checking = false;
	}

	async function setSongLink(on: boolean) {
		prefs.songLink = on;
		await api.setSetting('share_song_link', on ? 'true' : 'false');
	}

	async function setStickyShuffle(on: boolean) {
		settings.sticky_shuffle = on ? 'true' : 'false';
		await api.setSetting('sticky_shuffle', settings.sticky_shuffle);
	}

	async function setShuffleWhole(on: boolean) {
		settings.shuffle_whole_queue = on ? 'true' : 'false';
		await api.setSetting('shuffle_whole_queue', settings.shuffle_whole_queue);
	}

	async function setUpdateBanner(on: boolean) {
		settings.update_banner = on ? 'true' : 'false';
		await api.setSetting('update_banner', settings.update_banner);
	}

	async function setBeta(on: boolean) {
		settings.update_channel = on ? 'beta' : 'stable';
		await api.setSetting('update_channel', settings.update_channel);
		await recheckForUpdates();
	}

	async function setTrackNotifications(on: boolean) {
		settings.track_notifications = on ? 'true' : 'false';
		await api.setSetting('track_notifications', settings.track_notifications);
	}

	async function setTrackNotificationsFocused(on: boolean) {
		settings.track_notifications_focused = on ? 'true' : 'false';
		await api.setSetting('track_notifications_focused', settings.track_notifications_focused);
	}

	// The backend flips the real window decorations; `win.chrome` is what the SPA keys its own
	// corner rounding, resize borders and window buttons off, so it has to move with it.
	async function setSystemTitlebar(on: boolean) {
		const prev = win.chrome;
		settings.native_chrome = on ? 'on' : 'off';
		win.chrome = on ? 'on' : 'off';
		try {
			await api.setSetting('system_titlebar', on ? 'true' : 'false');
		} catch (e) {
			settings.native_chrome = prev;
			win.chrome = prev;
			toast.error(String(e));
		}
	}

	async function setPlayOnStart(on: boolean) {
		settings.play_on_start = on ? 'true' : 'false';
		await api.setSetting('play_on_start', settings.play_on_start);
	}

	async function setAutostart(on: boolean) {
		settings.autostart = on ? 'true' : 'false';
		try {
			await api.setSetting('autostart', settings.autostart);
		} catch (e) {
			settings.autostart = on ? 'false' : 'true'; // registration failed — revert the switch
			toast.error(String(e));
		}
	}

	async function setStartMinimized(on: boolean) {
		settings.start_minimized = on ? 'true' : 'false';
		try {
			await api.setSetting('start_minimized', settings.start_minimized);
		} catch (e) {
			settings.start_minimized = on ? 'false' : 'true';
			toast.error(String(e));
		}
	}

	async function toggleClient(name: string) {
		const set = new Set(disabled);
		if (set.has(name)) set.delete(name);
		else set.add(name);
		settings.disabled_stream_clients = [...set].join(',');
		await api.setSetting('disabled_stream_clients', settings.disabled_stream_clients);
	}

	async function saveProxy() {
		settings.proxy = proxyInput.trim();
		await api.setSetting('proxy', settings.proxy);
		toast.success(t('toasts.proxy_saved'));
	}

	async function doClearCaches() {
		clearing = true;
		try {
			await api.clearCaches();
			toast.success(t('toasts.caches_cleared'));
		} finally {
			clearing = false;
			loadStorage();
		}
	}
</script>

<!-- One row shape for the whole modal: label and description on the left, the control on the right,
     and an optional block underneath for the things that expand (lists, inputs, the changelog). -->
{#snippet row(o: {
	title: string;
	desc?: string;
	/** A legend swatch before the title (the storage bar). */
	dot?: string;
	badge?: string;
	/** After the title and badge, for a small info affordance that belongs to the title. */
	extra?: Snippet;
	control?: Snippet;
	below?: Snippet;
	tall?: boolean;
})}
	<div data-setting-row class="px-4 py-3.5">
		<div class="flex {o.tall ? 'items-start' : 'items-center'} justify-between gap-6">
			<div class="min-w-0">
				<div class="flex items-center gap-2">
					{#if o.dot}
						<span class="size-2 shrink-0 rounded-full" style:background={o.dot}></span>
					{/if}
					<span class="text-sm font-medium">{o.title}</span>
					{#if o.badge}
						<span
							class="rounded-full bg-primary/12 px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-primary"
						>
							{o.badge}
						</span>
					{/if}
					{#if o.extra}{@render o.extra()}{/if}
				</div>
				{#if o.desc}
					<p class="mt-1 max-w-prose text-xs leading-relaxed text-muted-foreground">{o.desc}</p>
				{/if}
			</div>
			{#if o.control}
				<div class="shrink-0">{@render o.control()}</div>
			{/if}
		</div>
		{#if o.below}
			<div class="mt-3">{@render o.below()}</div>
		{/if}
	</div>
{/snippet}

<!-- A result's title with the first word of the query marked. Only where lowercasing kept the
     length, or the slice would land off by a letter. -->
{#snippet marked(text: string)}
	{@const i = text.length === text.toLowerCase().length ? text.toLowerCase().indexOf(firstTerm) : -1}
	{#if i < 0}{text}{:else}{text.slice(0, i)}<mark class="rounded-[3px] bg-primary/25 text-foreground"
			>{text.slice(i, i + firstTerm.length)}</mark
		>{text.slice(i + firstTerm.length)}{/if}
{/snippet}

<Dialog.Root bind:open={ui.settingsOpen}>
	<!-- The Scrobbling and Appearance tabs put their live preview *beside* the controls rather than
	     under them, so they need the extra width; every other tab reads better narrow. Deliberately not animated:
	     transitioning the width relayouts the whole modal every frame, and WebKitGTK is the webview
	     that would pay for it. -->
	<Dialog.Content
		onkeydown={onDialogKey}
		onEscapeKeydown={(e) => {
			// The first Esc clears a search, the next one closes.
			if (query) {
				e.preventDefault();
				query = '';
			}
		}}
		class="gap-0 overflow-hidden p-0 {tab === 'scrobbling' || tab === 'themes' ? 'sm:max-w-5xl' : tab === 'hotkeys' ? 'sm:max-w-4xl' : 'sm:max-w-[50rem]'}"
	>
		<Dialog.Description class="sr-only">{t('settings.title')}</Dialog.Description>

		<div class="flex min-w-0 h-[min(38rem,80vh)]">
			<!-- Tab rail -->
			<nav data-settings-nav class="flex w-60 shrink-0 flex-col border-r bg-muted/40 p-3">
				<Dialog.Title class="px-3 pt-1 pb-4 font-heading text-base font-semibold">
					{t('settings.title')}
				</Dialog.Title>
				<div class="relative mb-2.5">
					<span class="pointer-events-none absolute inset-y-0 left-2.5 flex items-center text-muted-foreground">
						<HugeiconsIcon icon={Search01Icon} size={15} strokeWidth={2} />
					</span>
					<Input
						bind:ref={searchInput}
						bind:value={query}
						onkeydown={onSearchKey}
						placeholder={t('settings.search.placeholder')}
						aria-label={t('settings.search.placeholder')}
						autocomplete="off"
						spellcheck={false}
						class="h-8 rounded-lg pr-7 pl-8 text-[13px] md:text-[13px]"
					/>
					{#if !query}
						<span class="pointer-events-none absolute inset-y-0 right-2 flex items-center">
							<kbd class="rounded border px-1 font-mono text-[10px] leading-4 text-muted-foreground">/</kbd>
						</span>
					{/if}
				</div>
				<div class="flex flex-col gap-0.5">
					{#each TABS as tb (tb.id)}
						{@const active = !searching && tab === tb.id}
						<button
							onclick={() => {
								tab = tb.id;
								query = '';
							}}
							aria-current={active}
							class="flex w-full cursor-pointer items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm font-medium transition-colors {active
								? 'bg-background text-foreground shadow-sm ring-1 ring-border/70'
								: 'text-muted-foreground hover:bg-foreground/5 hover:text-foreground'}"
						>
							<HugeiconsIcon
								icon={tb.icon}
								size={17}
								strokeWidth={2}
								class={active ? 'text-primary' : ''}
							/>
							<span class="min-w-0 leading-tight">{tb.label}</span>
						</button>
					{/each}
				</div>
				{#if version}
					<span class="mt-auto px-3 pb-1 text-[11px] text-muted-foreground">v{version}</span>
				{/if}
			</nav>

			<!-- Content pane. min-w-0: a flex child's min-width is auto, so without it one wide row
			     (a long font name, a long path) widens the pane and pushes every tab off the modal. -->
			<div bind:this={pane} class="flex min-w-0 flex-1 flex-col">
				<!-- h-14 also keeps the dialog's close button clear of the first row. -->
				<header
					data-settings-header
					class="flex min-h-14 shrink-0 flex-col justify-center border-b px-6 py-2 pr-14"
				>
					<h2 class="text-sm font-semibold">{searching ? t('common.search') : currentTab.label}</h2>
					<p class="text-xs text-muted-foreground">
						{searching ? t('settings.search.hint') : currentTab.hint}
					</p>
				</header>

				{#if searching}
					<!-- No hover transition: these rows scroll (docs/UI-PERFORMANCE.md). -->
					<div class="min-w-0 flex-1 overflow-y-auto overflow-x-hidden px-6 py-5">
						{#each results as g (g.tab.id)}
							<section class={GROUP}>
								<h3 class={LABEL}>{g.tab.label}</h3>
								<div data-settings-card class={CARD}>
									{#each g.rows as e (e.title)}
										<button
											type="button"
											onclick={() => openResult(e)}
											class="flex w-full cursor-pointer items-center gap-3 px-4 py-3 text-left outline-none hover:bg-foreground/5 focus-visible:bg-foreground/5 focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:ring-inset"
										>
											<span class="min-w-0 flex-1">
												<span class="block text-sm font-medium">{@render marked(t(e.title))}</span>
												{#if e.desc}
													<span class="mt-0.5 block text-xs text-muted-foreground">{t(e.desc)}</span>
												{/if}
												{#if e.under}
													<span class="mt-0.5 block text-xs text-muted-foreground">
														{t('settings.search.shown_when', { setting: t(e.under) })}
													</span>
												{/if}
											</span>
											{#if e.section}
												<span class="shrink-0 text-xs text-muted-foreground">{t(e.section)}</span>
											{/if}
											<HugeiconsIcon
												icon={ArrowRight01Icon}
												size={14}
												strokeWidth={2}
												class="shrink-0 text-muted-foreground"
											/>
										</button>
									{/each}
								</div>
							</section>
						{:else}
							<div class="py-16 text-center">
								<p class="text-sm font-medium">{t('settings.search.empty', { query: query.trim() })}</p>
								<p class="mt-1.5 text-xs text-muted-foreground">{t('settings.search.empty_hint')}</p>
							</div>
						{/each}
					</div>
				{/if}
				<!-- Hidden, not unmounted, while a search shows: Esc brings the tab back as it was, an
				     unsaved edit in it included. -->
				<div class={searching ? 'hidden' : 'contents'}>
				{#if loaded && tab === 'scrobbling'}
					{#if isGuest}<GuestNotice />{:else}<ScrobbleSettings {settings} />{/if}
				{:else if tab === 'themes'}
					<AppearanceSettings />
				{:else}
				<!-- relative: an absolute child (the lyrics sources' sr-only live region) would otherwise
				     be laid out against the dialog, outside this pane, and make the overflow-hidden dialog
				     scrollable. scrollIntoView then scrolls the dialog too and clips its rail (#406). -->
				<div class="relative min-w-0 flex-1 overflow-y-auto overflow-x-hidden px-6 py-5">
					{#if !loaded}
						<p class="text-sm text-muted-foreground">{t('common.loading')}</p>
					{:else if tab === 'general'}
						<!-- The shortcuts list has no other entry point in the chrome. Closing settings
						     first: two stacked dialogs would trap focus in the wrong one. -->
						<button
							type="button"
							class="mb-5 inline-flex items-center gap-2 rounded-full border bg-muted/50 px-3 py-1 text-xs text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
							onclick={() => {
								ui.settingsOpen = false;
								ui.shortcutsOpen = true;
							}}
						>
							<HugeiconsIcon icon={KeyboardIcon} class="h-3.5 w-3.5" />
							<span
								>{shortcutsHint[0]}<kbd class="font-mono font-medium">{HELP_COMBO}</kbd>{shortcutsHint[1] ??
									''}</span
							>
						</button>
						<section class={GROUP}>
							<h3 class={LABEL}>{t('settings.sections.license')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({
									title: t('settings.general.license'),
									desc:
										license.status?.state === 'demo'
											? t('settings.general.license_demo', { days: license.status.demoDaysLeft })
											: t('settings.general.license_active', { hint: license.status?.keyHint ?? '' }),
									control: licenseButton
								})}
							</div>
						</section>

						<section class={GROUP}>
							<h3 class={LABEL}>{t('settings.sections.language')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({
									title: t('settings.general.language'),
									desc: t('settings.general.language_hint'),
									control: languageTrigger,
									below: langOpen ? languageList : undefined
								})}
							</div>
						</section>
						<section class={GROUP}>
							<h3 class={LABEL}>{t('settings.sections.activity')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({
									title: t('player.history'),
									desc: t('settings.playback.play_history_hint'),
									control: historySwitch
								})}
								{@render row({
									title: t('settings.general.pause_searches'),
									desc: t('settings.general.pause_searches_hint'),
									control: pauseSearchesSwitch
								})}
								{@render row({
									title: t('settings.general.clear_searches'),
									desc: t('settings.general.clear_searches_hint'),
									control: clearSearchesButton
								})}
								{@render row({
									title: t('settings.general.forget_searches'),
									desc: t('settings.general.forget_searches_hint'),
									control: forgetSearchesButton
								})}
							</div>
						</section>
						<section class={GROUP}>
							<h3 class={LABEL}>{t('settings.sections.system')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({
									title: t('settings.general.close_action'),
									desc: t('settings.general.close_action_hint'),
									control: closeActionSelect
								})}
								{@render row({
									title: t('settings.general.track_notifications'),
									desc: t('settings.general.track_notifications_hint'),
									control: trackNotificationsSwitch
								})}
								{#if trackNotificationsOn}
									{@render row({
										title: t('settings.general.track_notifications_focused'),
										desc: t('settings.general.track_notifications_focused_hint'),
										control: trackNotificationsFocusedSwitch
									})}
								{/if}
								{@render row({
									title: t('settings.general.play_on_start'),
									desc: t('settings.general.play_on_start_hint'),
									control: playOnStartSwitch
								})}
								{@render row({
									title: t('settings.general.autostart'),
									desc: t('settings.general.autostart_hint'),
									control: autostartSwitch
								})}
								{#if autostartOn}
									{@render row({
										title: t('settings.general.start_minimized'),
										desc: t('settings.general.start_minimized_hint'),
										control: startMinimizedSwitch
									})}
								{/if}
								{#if !systemTitlebarFixed}
									{@render row({
										title: t('settings.general.system_titlebar'),
										desc: t('settings.general.system_titlebar_hint'),
										control: systemTitlebarSwitch
									})}
								{/if}
								{@render row({
									title: t('settings.general.song_link'),
									desc: t('settings.general.song_link_hint'),
									control: songLinkSwitch
								})}
							</div>
						</section>
					{:else if tab === 'playback'}
						<section class={GROUP}>
							<h3 class={LABEL}>{t('settings.sections.audio')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({
									title: t('settings.playback.audio_quality'),
									desc: t(
										prefs.dataSaver
											? 'settings.playback.quality_saver'
											: 'settings.playback.audio_quality_hint'
									),
									control: qualityPicker
								})}
								{@render row({
									title: t('settings.playback.normalize_volume'),
									desc: t('settings.playback.normalize_volume_hint'),
									control: normalizeSwitch,
									tall: true
								})}
								{@render row({
									title: t('settings.playback.android_sound'),
									desc: t('settings.playback.android_sound_hint'),
									control: androidSoundSwitch,
									tall: true
								})}
								{@render row({
									title: t('settings.playback.autoplay'),
									desc: t('settings.playback.autoplay_hint'),
									control: autoplaySwitch
								})}
								{@render row({
									title: t('player.lock_queue'),
									desc: t('player.lock_queue_hint'),
									control: queueLockSwitch
								})}
								{@render row({
									title: t('hidden.focus.title'),
									desc: t('hidden.focus.desc'),
									control: queueFocusSelect
								})}
								{@render row({
									title: t('settings.playback.crossfade'),
									badge: t('settings.themes.experimental'),
									desc: t('settings.playback.crossfade_hint'),
									control: crossfadeSwitch,
									tall: true
								})}
								{@render row({
									title: t('settings.playback.dj'),
									desc: t('settings.playback.dj_hint'),
									control: djSwitch,
									tall: true
								})}
								{#if prefs.djPro}
									{@render row({
										title: t('settings.playback.dj_pro'),
										desc: t('settings.playback.dj_pro_hint'),
										control: djProSwitch,
										tall: true
									})}
								{/if}
								{#if crossfadeOn || djOn}
									{@render row({
										title: t('settings.playback.crossfade_duration'),
										desc: t('settings.playback.crossfade_duration_hint'),
										control: crossfadeSlider,
										tall: true
									})}
								{/if}
								{@render row({
									title: t('settings.playback.prevent_duplicates'),
									desc: t('settings.playback.prevent_duplicates_hint'),
									control: dupSwitch,
									tall: true
								})}
								<!-- there is no media watcher on macOS, so the setting isn't offered there -->
								{#if !IS_MAC}
									{@render row({
										title: t('settings.playback.auto_pause_other_audio'),
										desc: t('settings.playback.auto_pause_other_audio_hint'),
										control: autoPauseSwitch,
										tall: true
									})}
								{/if}
								{@render row({
									title: t('settings.playback.sticky_shuffle'),
									desc: t('settings.playback.sticky_shuffle_hint'),
									control: stickyShuffleSwitch,
									tall: true
								})}
								{@render row({
									title: t('settings.playback.shuffle_whole_queue'),
									desc: t('settings.playback.shuffle_whole_queue_hint'),
									control: shuffleWholeSwitch,
									tall: true
								})}
							</div>
						</section>
						<section class={GROUP}>
							<h3 class={LABEL}>{t('settings.sections.connection')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({
									title: t('settings.playback.data_saver'),
									desc: t('settings.playback.data_saver_hint'),
									control: dataSaverSwitch
								})}
								{@render row({
									title: t('offline.mode'),
									desc: t('offline.setting_hint'),
									control: offlineSwitch
								})}
								{@render row({
									title: t('offline.auto'),
									desc: t('offline.auto_hint'),
									control: autoOfflineSwitch
								})}
								{@render row({
									title: t('rescue.row'),
									desc: t('rescue.row_hint'),
									control: rescueButton
								})}
							</div>
						</section>
						<section class={GROUP}>
							<h3 class={LABEL}>{t('settings.sections.video')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({
									title: t('settings.playback.music_videos'),
									badge: t('settings.themes.experimental'),
									desc: t('settings.playback.music_videos_hint'),
									control: musicVideoSwitch,
									tall: true
								})}
								{#if musicVideosOn}
									{@render row({
										title: t('settings.playback.videos_first'),
										desc: t('settings.playback.videos_first_hint'),
										control: videosFirstSwitch,
										tall: true
									})}
									{@render row({
										title: t('settings.playback.ambient_light'),
										badge: t('settings.themes.experimental'),
										desc: t('settings.playback.ambient_light_hint'),
										extra: ambientGpu,
										control: ambientSwitch,
										tall: true
									})}
								{/if}
								{@render row({
									title: t('settings.playback.sponsorblock'),
									desc: t('settings.playback.sponsorblock_hint'),
									control: sponsorblockSwitch,
									tall: true
								})}
								{@render row({
									title: t('settings.playback.animated_covers'),
									desc: t('settings.playback.animated_covers_hint'),
									control: animatedCoversSwitch,
									tall: true
								})}
								{@render row({
									title: t('settings.playback.hide_videos'),
									desc: t('settings.playback.hide_videos_hint'),
									control: hideVideoSwitch,
									tall: true
								})}
							</div>
						</section>
						<section class={GROUP}>
							<h3 class={LABEL}>{t('hidden.title')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({
									title: t('hidden.title'),
									desc: t('hidden.desc'),
									below: hiddenList
								})}
							</div>
						</section>
						<section class={GROUP} id="settings-lyrics">
							<h3 class={LABEL}>{t('settings.sections.lyrics')}</h3>
							<div class="space-y-3">
								<EnhancedLyricsSettings />
								<LyricsSourcesSettings {settings} />
							</div>
							<div data-settings-card class="mt-3 {CARD}">
								{@render row({
									title: t('settings.playback.lyrics_prefer_words'),
									desc: t('settings.playback.lyrics_prefer_words_hint'),
									control: preferWordsSwitch,
									tall: true
								})}
								{@render row({
									title: t('settings.playback.lyrics_whole_line'),
									desc: t('settings.playback.lyrics_whole_line_hint'),
									control: wholeLineSwitch,
									tall: true
								})}
							</div>
						</section>
						<section class={GROUP} id="settings-karaoke">
							<h3 class="{LABEL} flex items-center gap-2">
								{t('karaoke.settings.title')}
								<ExperimentalBadge tooltip={t('karaoke.experimental_tooltip')} />
							</h3>
							<div class={CARD}>
								{@render row({
									title: t('karaoke.settings.model'),
									desc: t('karaoke.settings.model_desc'),
									control: karaokeModelControl,
									below: karaokeModelBelow,
									tall: true
								})}
								{@render row({
									title: t('karaoke.settings.cache_limit'),
									desc: t('karaoke.settings.cache_limit_desc'),
									control: karaokeCacheLimitControl
								})}
								{@render row({
									title: t('karaoke.settings.cache_used'),
									desc: t('karaoke.settings.cache_used_desc'),
									control: karaokeCacheUsedControl
								})}
								<!-- Only where there is a graphics card path. Auto only where it can judge the card
								     (Windows); elsewhere the card is opt-in and the text says so. -->
								{#if karaokeAvailability.gpuSupported}
									{@render row({
										title: t('karaoke.settings.device'),
										desc: karaokeAvailability.autoSupported
											? t('karaoke.settings.device_desc')
											: t('karaoke.settings.device_desc_opt_in'),
										control: karaokeDeviceControl
									})}
								{/if}
								{@render row({
									title: t('karaoke.settings.status'),
									desc: t('karaoke.settings.status_desc'),
									control: karaokeStatusControl
								})}
								{@render row({
									title: t('karaoke.settings.credit'),
									desc: t('karaoke.consent.credit'),
									control: karaokeCreditControl
								})}
							</div>
						</section>
						<section class={GROUP}>
							<h3 class={LABEL}>{t('settings.sections.advanced')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({ title: t('settings.general.stream_clients'), below: clientList })}
							</div>
						</section>
					{:else if tab === 'devices'}
						{#if isGuest}<GuestNotice />{:else}<DevicesSettings {settings} />{/if}
					{:else if tab === 'hotkeys'}
						<GlobalHotkeysSettings />
					{:else if tab === 'data'}
						<section class={GROUP}>
							<h3 class={LABEL}>{t('settings.sections.network')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({
									title: t('settings.general.proxy'),
									desc: t('settings.general.proxy_hint'),
									below: proxyForm
								})}
							</div>
						</section>
						<BackupSettings {row} />
						<section class={GROUP}>
							<h3 class={LABEL}>{t('settings.sections.downloads')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({
									title: t('downloads.settings.folder'),
									desc: downloadFolder || t('downloads.settings.folder_hint'),
									control: downloadFolderButton
								})}
								{@render row({
									title: t('downloads.settings.subfolders'),
									desc: t('downloads.settings.subfolders_hint'),
									control: downloadSubfoldersSwitch
								})}
								{@render row({
									title: t('downloads.settings.on_like'),
									desc: t('downloads.settings.on_like_hint'),
									control: downloadOnLikeSwitch
								})}
							</div>
						</section>
						<section class={GROUP}>
							<h3 class={LABEL}>{t('settings.sections.storage')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({
									title: t('settings.data.used'),
									desc: t('settings.data.used_hint'),
									control: usageTotalText,
									below: usageBar
								})}
								{#each STORAGE as s (s.id)}
									<!-- The action rides next to the title at its height, so every size stays in one column. -->
									{#snippet action()}
										{#if s.id === 'audio'}
											{@render clearButton()}
										{:else if s.id === 'karaoke'}
											{@render karaokeClearButton(true)}
										{:else if s.id === 'models'}
											<Button variant="outline" size="xs" class="h-5 px-2" onclick={showKaraokeSettings}>
												{t('settings.data.manage')}
											</Button>
										{/if}
									{/snippet}
									{#snippet size()}
										<span class="text-xs text-muted-foreground tabular-nums">
											{usage ? formatCacheSize(usage[s.id]) : '…'}
										</span>
									{/snippet}
									{@render row({
										title: t(`settings.data.${s.id}`),
										desc: t(s.hint),
										dot: s.color,
										extra: action,
										control: size,
										tall: true
									})}
								{/each}
							</div>
						</section>
					{:else if tab === 'about'}
						<div
							class="mb-7 rounded-xl border bg-gradient-to-br from-primary/8 to-transparent px-4 py-4"
						>
							<div class="flex items-center gap-2">
								<span class="font-heading text-lg font-bold">Aura Hi-Res</span>
								{#if version}
									<span
										class="rounded-full bg-primary/12 px-2 py-0.5 text-[11px] font-semibold text-primary"
									>
										v{version}
									</span>
								{/if}
							</div>
							<p class="mt-1.5 max-w-prose text-xs leading-relaxed text-muted-foreground">
								{t('settings.about.description')}
							</p>
							<!-- Legal notice (GPL-3.0 §5a, §5d): the author of this version and the program it
							     modifies. A proper notice, so it is the same in every language. -->
							<p class="mt-2 text-xs text-muted-foreground" data-testid="about-legal">
								Aura Hi-Res © 2026 hck0n3. Basado en Limusic —
								<button
									type="button"
									class="cursor-pointer underline underline-offset-2 hover:text-foreground"
									onclick={() => api.openExternal('https://www.gnu.org/licenses/gpl-3.0.html')}
								>GPL-3.0</button>
							</p>
							<p class="mt-2 max-w-prose text-xs leading-relaxed text-muted-foreground">
								{t('settings.about.source_hint')}
								<button
									type="button"
									class="cursor-pointer underline underline-offset-2 hover:text-foreground"
									onclick={() => openSource()}
								>{t('settings.about.source')}</button>
								·
								<button
									type="button"
									class="cursor-pointer underline underline-offset-2 hover:text-foreground"
									onclick={() => openSource('THIRD-PARTY-NOTICES.md')}
								>{t('settings.about.notices')}</button>
							</p>
						</div>

						<section class={GROUP}>
							<h3 class={LABEL}>{t('settings.sections.updates')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({
									title: t('settings.about.check_updates'),
									desc: updateState.available && !updateState.canInstall
										? `${availableMessage(updateState.available)} ${t('settings.about.update_packaged')}`
										: updateState.available
											? availableMessage(updateState.available)
											: t('settings.about.up_to_date'),
									control: updateButton,
									below: updateState.available?.news.length
										? updateNews
										: updateResult && !updateState.available
											? updateAlert
											: undefined
								})}
								{@render row({
									title: t('settings.general.update_banner'),
									desc: t('settings.general.update_banner_hint'),
									control: bannerSwitch,
									tall: true
								})}
								{@render row({
									title: t('settings.about.beta'),
									desc: t('settings.about.beta_hint'),
									control: betaSwitch,
									tall: true
								})}
							</div>
						</section>

						<section class={GROUP}>
							<h3 class={LABEL}>{t('settings.sections.report')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({
									title: t('settings.about.diagnostics'),
									desc: t('settings.about.diagnostics_hint'),
									control: copyDiagButton,
									tall: true,
									below: diagError ? diagAlert : undefined
								})}
								{@render row({
									title: t('settings.about.diagnostics_save'),
									desc: t('settings.about.diagnostics_save_hint'),
									control: saveDiagButton
								})}
								{@render row({
									title: t('settings.about.report_issue'),
									desc: t('settings.about.report_issue_hint'),
									control: reportButton
								})}
								{@render row({
									title: t('settings.about.write_us'),
									desc: t('settings.about.write_us_hint', { email: SUPPORT_EMAIL }),
									control: writeButtons
								})}
								{@render row({
									title: t('settings.about.service'),
									desc: t('settings.about.service_hint'),
									control: serviceButton,
									below: services ? serviceList : undefined
								})}
							</div>
						</section>

						<section class={GROUP}>
							<h3 class={LABEL}>{t('settings.sections.whats_new')}</h3>
							<div data-settings-card class={CARD}>
								{@render row({
									title: t('settings.about.changelog'),
									desc: t('settings.about.version').replace('{version}', version),
									below: changelog
								})}
							</div>
						</section>
					{/if}
				</div>
				{/if}
				</div>
			</div>
		</div>
	</Dialog.Content>
</Dialog.Root>

<!-- Controls. Split out so the rows above read as a list of settings rather than a wall of markup. -->
<!-- Picking refreshes the page behind the dialog once Rust has the new language: half of what is on
     screen is YouTube's own text (#274), and that half only changes on the next fetch. -->
{#snippet languageTrigger()}
	<button
		type="button"
		onclick={() => (langOpen = !langOpen)}
		aria-expanded={langOpen}
		aria-label="{t('settings.general.language')}: {currentLocaleLabel}"
		class="flex h-9 w-44 shrink-0 cursor-pointer items-center gap-2 rounded-4xl border border-input bg-input/30 px-3 text-sm transition-colors hover:bg-input/50"
	>
		<HugeiconsIcon icon={Globe02Icon} strokeWidth={2} class="size-4 shrink-0 text-muted-foreground" />
		<span class="flex-1 truncate text-left">{currentLocaleLabel}</span>
		<HugeiconsIcon
			icon={ArrowDown01Icon}
			strokeWidth={2}
			class="size-4 shrink-0 text-muted-foreground transition-transform {langOpen ? 'rotate-180' : ''}"
		/>
	</button>
{/snippet}

{#snippet languageList()}
	<LanguagePicker
		onclose={() => (langOpen = false)}
		onpick={(id) => {
			langOpen = false;
			setLocale(id).then(refreshLanguage);
		}}
	/>
{/snippet}

{#snippet licenseButton()}
	<Button
		size="sm"
		variant="outline"
		onclick={() => {
			ui.settingsOpen = false;
			license.open = true;
		}}
	>
		{license.status?.state === 'demo'
			? t('settings.general.license_subscribe')
			: t('settings.general.license_manage')}
	</Button>
{/snippet}
{#snippet downloadFolderButton()}
	<Button variant="outline" size="sm" onclick={pickDownloadFolder}>{t('downloads.settings.change')}</Button>
{/snippet}
{#snippet downloadSubfoldersSwitch()}<Switch
		checked={settings.download_subfolders !== 'false'}
		onCheckedChange={(on) => setDownloadOption('download_subfolders', on)}
	/>{/snippet}
{#snippet downloadOnLikeSwitch()}<Switch
		checked={settings.download_on_like !== 'false'}
		onCheckedChange={(on) => setDownloadOption('download_on_like', on)}
	/>{/snippet}
{#snippet pauseSearchesSwitch()}<Switch
		checked={prefs.searchPaused}
		onCheckedChange={setSearchPaused}
	/>{/snippet}
{#snippet clearSearchesButton()}
	<Button
		variant="outline"
		size="sm"
		disabled={searches === 'cleared' || !personal.searches.length}
		onclick={() => {
			clearSearches();
			searches = 'cleared';
		}}
	>
		{t(
			searches === 'cleared'
				? 'settings.general.clear_searches_done'
				: 'settings.general.clear_searches_button'
		)}
	</Button>
{/snippet}
{#snippet forgetSearchesButton()}
	<Button
		variant="outline"
		size="sm"
		disabled={forgot}
		onclick={() => api.searchForgotten().then(() => (forgot = true), (e) => toast.error(String(e)))}
	>
		{t(forgot ? 'settings.general.forget_searches_done' : 'settings.general.forget_searches_button')}
	</Button>
{/snippet}
{#snippet dataSaverSwitch()}<Switch checked={prefs.dataSaver} onCheckedChange={setDataSaver} />{/snippet}
{#snippet historySwitch()}<Switch checked={historyOn} onCheckedChange={setHistory} />{/snippet}
{#snippet closeActionSelect()}
	<Select.Root
		type="single"
		value={closeAction}
		onValueChange={(v) => {
			settings.close_action = v;
			api.setSetting('close_action', v).catch((e) => toast.error(String(e)));
		}}
	>
		<Select.Trigger class="w-48 shrink-0" aria-label={t('settings.general.close_action')}>
			<span class="flex-1 truncate text-left">
				{t(CLOSE_ACTIONS.find((a) => a.value === closeAction)!.label)}
			</span>
		</Select.Trigger>
		<Select.Content>
			{#each CLOSE_ACTIONS as a (a.value)}
				<Select.Item value={a.value} label={t(a.label)}>{t(a.label)}</Select.Item>
			{/each}
		</Select.Content>
	</Select.Root>
{/snippet}
{#snippet trackNotificationsSwitch()}<Switch
		checked={trackNotificationsOn}
		onCheckedChange={setTrackNotifications}
	/>{/snippet}
{#snippet trackNotificationsFocusedSwitch()}<Switch
		checked={trackNotificationsFocusedOn}
		onCheckedChange={setTrackNotificationsFocused}
	/>{/snippet}
{#snippet playOnStartSwitch()}<Switch checked={playOnStartOn} onCheckedChange={setPlayOnStart} />{/snippet}
{#snippet autostartSwitch()}<Switch checked={autostartOn} onCheckedChange={setAutostart} />{/snippet}
{#snippet startMinimizedSwitch()}<Switch checked={startMinimizedOn} onCheckedChange={setStartMinimized} />{/snippet}
{#snippet systemTitlebarSwitch()}<Switch
		checked={systemTitlebarOn}
		onCheckedChange={setSystemTitlebar}
	/>{/snippet}
{#snippet songLinkSwitch()}<Switch checked={prefs.songLink} onCheckedChange={setSongLink} />{/snippet}
{#snippet offlineSwitch()}<Switch
		checked={offline.manual}
		onCheckedChange={(on) => setOfflineMode(on).catch((e) => toast.error(String(e)))}
	/>{/snippet}
{#snippet autoOfflineSwitch()}<Switch
		checked={offline.auto}
		onCheckedChange={(on) => setAutoOffline(on).catch((e) => toast.error(String(e)))}
	/>{/snippet}
{#snippet rescueButton()}
	<Button variant="outline" size="sm" onclick={() => (ui.rescueOpen = true)}>{t('rescue.run')}</Button>
{/snippet}
{#snippet queueFocusSelect()}
	<Select.Root
		type="single"
		value={queueFocus}
		onValueChange={(v) => {
			settings.queue_focus = v;
			api.setSetting('queue_focus', v).catch((e) => toast.error(String(e)));
		}}
	>
		<Select.Trigger class="w-48 shrink-0" aria-label={t('hidden.focus.title')}>
			<span class="flex-1 truncate text-left">
				{t(QUEUE_FOCUS.find((f) => f.value === queueFocus)!.label)}
			</span>
		</Select.Trigger>
		<Select.Content>
			{#each QUEUE_FOCUS as f (f.value)}
				<Select.Item value={f.value} label={t(f.label)}>{t(f.label)}</Select.Item>
			{/each}
		</Select.Content>
	</Select.Root>
{/snippet}
{#snippet queueLockSwitch()}<Switch
		checked={prefs.queueLocked}
		onCheckedChange={(on) => setQueueLocked(on).catch((e) => toast.error(String(e)))}
	/>{/snippet}
{#snippet autoplaySwitch()}<Switch checked={prefs.autoplay} onCheckedChange={setAutoplay} />{/snippet}

{#snippet crossfadeSwitch()}<Switch checked={crossfadeOn} onCheckedChange={setCrossfade} />{/snippet}

{#snippet djProSwitch()}<Switch checked={prefs.dj === 'pro'} onCheckedChange={(on) => setDj(on ? 'pro' : 'off')} />{/snippet}

{#snippet djSwitch()}<Switch checked={prefs.dj === 'transition'} onCheckedChange={(on) => setDj(on ? 'transition' : 'off')} />{/snippet}

{#snippet crossfadeSlider()}
	<div class="flex w-44 shrink-0 items-center gap-3">
		<Slider
			type="single"
			aria-label={t('settings.playback.crossfade_duration')}
			min={1}
			max={10}
			step={1}
			value={crossfadeSecs}
			onValueChange={setCrossfadeSecs}
		/>
		<span class="w-8 shrink-0 text-right font-mono text-xs text-muted-foreground">
			{t('settings.playback.crossfade_seconds', { secs: crossfadeSecs })}
		</span>
	</div>
{/snippet}
{#snippet dupSwitch()}<Switch
		checked={preventDuplicatesOn}
		onCheckedChange={setPreventDuplicates}
	/>{/snippet}
{#snippet autoPauseSwitch()}<Switch
		checked={autoPauseOn}
		onCheckedChange={setAutoPause}
	/>{/snippet}
{#snippet stickyShuffleSwitch()}<Switch
		checked={stickyShuffleOn}
		onCheckedChange={setStickyShuffle}
	/>{/snippet}
{#snippet shuffleWholeSwitch()}<Switch
		checked={shuffleWholeOn}
		onCheckedChange={setShuffleWhole}
	/>{/snippet}
{#snippet androidSoundSwitch()}<Switch checked={androidSoundOn} onCheckedChange={setAndroidSound} />{/snippet}
{#snippet normalizeSwitch()}<Switch checked={normalizeOn} onCheckedChange={setNormalize} />{/snippet}
{#snippet musicVideoSwitch()}<Switch checked={musicVideosOn} onCheckedChange={setMusicVideos} />{/snippet}
{#snippet videosFirstSwitch()}<Switch checked={videosFirstOn} onCheckedChange={setVideosFirst} />{/snippet}
{#snippet animatedCoversSwitch()}<Switch
		checked={animatedCoversOn}
		onCheckedChange={setAnimatedCovers}
	/>{/snippet}
{#snippet sponsorblockSwitch()}<Switch
		checked={sponsorblockOn}
		onCheckedChange={setSponsorblock}
	/>{/snippet}
{#snippet ambientSwitch()}<Switch checked={ambientOn} onCheckedChange={setAmbient} />{/snippet}
<!-- The GPU note, behind a warning glyph by the title: it matters to the few whose card is weak,
     and a paragraph under the switch read as a reason not to try it. A popover rather than a
     tooltip, so it opens on a click or a key and can hold the link. -->
{#snippet ambientGpu()}
	<Popover.Root>
		<Popover.Trigger
			class="-m-1 cursor-pointer rounded-md p-1 text-muted-foreground transition-colors hover:text-foreground data-[state=open]:text-foreground"
			aria-label={t('settings.playback.ambient_light_gpu_title')}
			title={t('settings.playback.ambient_light_gpu_title')}
		>
			<HugeiconsIcon icon={Alert02Icon} size={14} strokeWidth={1.8} />
		</Popover.Trigger>
		<Popover.Content side="top" align="start" class="w-80 gap-3">
			<div class="flex items-start gap-2.5">
				<HugeiconsIcon icon={Alert02Icon} size={16} strokeWidth={1.8} class="mt-0.5 shrink-0" />
				<div class="min-w-0">
					<p class="text-sm font-semibold">{t('settings.playback.ambient_light_gpu_title')}</p>
					<p class="mt-1 text-xs leading-relaxed text-muted-foreground">
						{t('settings.playback.ambient_light_gpu')}
					</p>
				</div>
			</div>
			<Button
				variant="secondary"
				size="sm"
				class="self-start"
				onclick={() => api.openExternal('https://www.videocardbenchmark.net/gpu_list.php')}
			>
				<HugeiconsIcon icon={LinkSquare02Icon} size={15} strokeWidth={1.8} />
				{t('settings.playback.ambient_light_gpu_check')}
			</Button>
		</Popover.Content>
	</Popover.Root>
{/snippet}
{#snippet preferWordsSwitch()}<Switch checked={preferWordsOn} onCheckedChange={setPreferWords} />{/snippet}
{#snippet wholeLineSwitch()}<Switch
		aria-label={t('settings.playback.lyrics_whole_line')}
		checked={appearance.lyricsWholeLine}
		onCheckedChange={(on) => setAppearance({ lyricsWholeLine: on })}
	/>{/snippet}
{#snippet hideVideoSwitch()}<Switch checked={hideVideosOn} onCheckedChange={setHideVideos} />{/snippet}
{#snippet bannerSwitch()}<Switch checked={updateBannerOn} onCheckedChange={setUpdateBanner} />{/snippet}
{#snippet betaSwitch()}<Switch checked={betaOn} onCheckedChange={setBeta} />{/snippet}

<!-- Segmented, not three buttons: the options are one exclusive choice and should look like it. -->
{#snippet qualityPicker()}
	<div class="flex rounded-lg bg-muted p-0.5">
		{#each QUALITIES as q (q.id)}
			<button
				type="button"
				onclick={() => setQuality(q.id)}
				disabled={prefs.dataSaver}
				aria-pressed={quality === q.id}
				class="cursor-pointer rounded-md px-3.5 py-1.5 text-xs font-medium transition-colors {quality ===
				q.id
					? 'bg-background text-foreground shadow-sm'
					: 'text-muted-foreground hover:text-foreground'}"
			>
				{t(q.key)}
			</button>
		{/each}
	</div>
{/snippet}

{#snippet clientList()}
	<p class="mb-3 max-w-prose text-xs leading-relaxed text-muted-foreground">
		{t('settings.general.stream_clients_hint', { var: 'AURA_DISABLED_CLIENTS' })}
	</p>
	<div class="flex flex-col gap-2">
		{#each clients as name (name)}
			<div class="flex items-center justify-between rounded-lg bg-muted/60 py-1.5 pr-2 pl-3">
				<span class="font-mono text-xs">{name}</span>
				<Switch checked={!disabled.has(name)} onCheckedChange={() => toggleClient(name)} />
			</div>
		{/each}
	</div>
{/snippet}

{#snippet hiddenList()}<HiddenList />{/snippet}

{#snippet proxyForm()}
	<form
		class="flex gap-2"
		onsubmit={(e) => {
			e.preventDefault();
			saveProxy();
		}}
	>
		<Input bind:value={proxyInput} placeholder={t('settings.general.proxy_placeholder')} />
		<Button type="submit" variant="outline">{t('common.save')}</Button>
	</form>
{/snippet}

{#snippet clearButton()}
	<Button variant="outline" size="xs" class="h-5 px-2" onclick={doClearCaches} disabled={clearing}>
		{clearing ? t('common.loading') : t('settings.data.clear_cache_button')}
	</Button>
{/snippet}

{#snippet usageTotalText()}
	<span class="text-sm font-medium tabular-nums">{usage ? formatCacheSize(usageTotal) : '…'}</span>
{/snippet}

<!-- One segment per kind, sized by its share; the rows below are its legend. -->
{#snippet usageBar()}
	<div class="flex h-2 gap-0.5 overflow-hidden rounded-full {usage ? '' : 'bg-muted'}">
		{#each STORAGE as s (s.id)}
			{#if usage && usageTotal > 0 && usage[s.id] > 0}
				<div
					class="min-w-1 basis-0"
					style:flex-grow={usage[s.id] / usageTotal}
					style:background={s.color}
				></div>
			{/if}
		{/each}
	</div>
{/snippet}

{#snippet copyDiagButton()}
	<Button variant="secondary" size="sm" onclick={copyDiagnostics} disabled={diagState === 'busy'}>
		{diagState === 'copied' ? t('settings.about.diagnostics_copied') : t('settings.about.copy')}
	</Button>
{/snippet}

{#snippet saveDiagButton()}
	<Button variant="secondary" size="sm" onclick={saveDiagnostics} disabled={diagState === 'busy'}>
		{diagState === 'saved' ? t('settings.about.diagnostics_saved') : t('common.save')}
	</Button>
{/snippet}

{#snippet reportButton()}
	<Button size="sm" onclick={openBugForm}>{t('settings.about.report_issue_button')}</Button>
{/snippet}

{#snippet writeButtons()}
	<div class="flex flex-wrap justify-end gap-2">
		<Button variant="secondary" size="sm" onclick={() => writeUs('idea')}>
			{t('settings.about.write_idea')}
		</Button>
		<Button size="sm" onclick={() => writeUs('bug')}>{t('settings.about.write_bug')}</Button>
	</div>
{/snippet}

{#snippet serviceButton()}
	<Button variant="secondary" size="sm" onclick={checkServices} disabled={checking}>
		{t(checking ? 'settings.about.service_checking' : 'settings.about.service_check')}
	</Button>
{/snippet}

{#snippet serviceList()}
	<ul class="mt-3 flex flex-col gap-2 text-sm">
		{#each services ?? [] as s (s.id)}
			<li class="flex items-center gap-3">
				<span class="size-2 shrink-0 rounded-full {s.ms === null ? 'bg-destructive' : 'bg-primary'}"></span>
				<span class="min-w-0 flex-1">{t(`settings.about.service_${s.id}`)}</span>
				<span class="text-muted-foreground tabular-nums">
					{s.ms === null
						? t('settings.about.service_down')
						: t('settings.about.service_up', { ms: s.ms })}
				</span>
			</li>
		{/each}
	</ul>
{/snippet}

{#snippet diagAlert()}
	<Alert variant="destructive" class="mt-3">
		<AlertDescription>{diagError}</AlertDescription>
	</Alert>
{/snippet}

{#snippet updateButton()}
	{#if updateState.available && !updateState.canInstall}
		<Button size="sm" onclick={openDownloadPage} disabled={updateState.copying}>
			{updateState.copying ? installLabel() : t('settings.about.download_page')}
		</Button>
	{:else if updateState.available}
		<Button size="sm" onclick={installUpdate} disabled={updateState.installing || updateState.copying}>
			{installLabel()}
		</Button>
	{:else}
		<Button variant="outline" size="sm" onclick={checkUpdates} disabled={updateState.checking}>
			{updateState.checking ? t('settings.about.checking_updates') : t('settings.about.check_updates')}
		</Button>
	{/if}
{/snippet}

{#snippet updateAlert()}
	<Alert variant={updateResult?.error ? 'destructive' : 'default'}>
		<AlertDescription>{updateResult?.message}</AlertDescription>
	</Alert>
{/snippet}

{#snippet updateNews()}
	<NewsList items={updateState.available?.news ?? []} />
{/snippet}

{#snippet changelog()}
	<Changelog current={version} />
{/snippet}

{#snippet karaokeDeviceControl()}
	<Select.Root
		type="single"
		value={karaokeAvailability.device}
		onValueChange={(v) => void setKaraokeDevice(v as api.KaraokeDevice)}
	>
		<Select.Trigger class="w-48 shrink-0" aria-label={t('karaoke.settings.device')}>
			<span class="flex-1 truncate text-left">
				{karaokeDeviceOptions.find((o) => o.value === karaokeAvailability.device)?.label ?? karaokeDeviceOptions[0].label}
			</span>
		</Select.Trigger>
		<Select.Content>
			{#each karaokeDeviceOptions as opt (opt.value)}
				<Select.Item value={opt.value} label={opt.label}>{opt.label}</Select.Item>
			{/each}
		</Select.Content>
	</Select.Root>
{/snippet}

{#snippet karaokeModelControl()}
	<Select.Root
		type="single"
		value={karaokeSelection.model}
		onValueChange={setKaraokeModel}
	>
		<Select.Trigger class="w-48 shrink-0" aria-label={t('karaoke.settings.model')}>
			<span class="flex-1 truncate text-left">
				{karaokeModelOptions.find((o) => o.value === karaokeSelection.model)?.label ?? karaokeSelection.model}
			</span>
		</Select.Trigger>
		<Select.Content>
			{#each karaokeModelOptions as opt (opt.value)}
				<Select.Item value={opt.value} label={opt.label}>{opt.label}</Select.Item>
			{/each}
		</Select.Content>
	</Select.Root>
{/snippet}

{#snippet karaokeModelBelow()}
	{@const currentModelSt = karaokeModels[karaokeSelection.model] ?? karaokeModels.light}
	{@const sizeStr = tierMB(karaokeSelection.model)}
	{@const downloadedStr = (currentModelSt.downloaded / 1048576).toFixed(1)}
	{@const totalStr = (currentModelSt.total / 1048576).toFixed(1)}
	{@const anyDownloading = Object.values(karaokeModels).some((m) => m.downloading)}
	{@const isDisabled = playback.karaoke || anyDownloading}
	{@const disableReason = playback.karaoke ? t('karaoke.settings.delete_in_use') : anyDownloading ? t('karaoke.settings.delete_in_use') : ''}
	<div class="flex items-center justify-between pt-1">
		<span class="text-xs text-muted-foreground flex items-center gap-2">
			{#if currentModelSt.installed}
				<span>{t('karaoke.settings.model_installed', { size: sizeStr })}</span>
				<Button
					variant="outline"
					size="sm"
					class="h-6 px-2 text-xs"
					disabled={isDisabled}
					title={isDisabled ? disableReason : undefined}
					onclick={() => {
						if (deleteConfirmModel === karaokeSelection.model) {
							deleteConfirmModel = null;
							deleteKaraokeModel(karaokeSelection.model);
						} else {
							deleteConfirmModel = karaokeSelection.model;
						}
					}}
				>
					{deleteConfirmModel === karaokeSelection.model ? t('karaoke.settings.delete_confirm') : t('karaoke.settings.delete')}
				</Button>
			{:else if currentModelSt.downloading}
				{downloadedStr} / {totalStr} MB
			{:else}
				{t('karaoke.settings.model_missing')}
			{/if}
		</span>
		{#if !currentModelSt.installed && !currentModelSt.downloading}
			<Button size="sm" onclick={() => { karaokeConsent.model = karaokeSelection.model; karaokeConsent.enableAfter = false; karaokeConsent.open = true; }}>
				{t('karaoke.download')}
			</Button>
		{:else if currentModelSt.downloading}
			<Button variant="outline" size="sm" onclick={cancelKaraokeModelDownload}>
				{t('karaoke.cancel')}
			</Button>
		{/if}
	</div>
{/snippet}

{#snippet karaokeStatusControl()}
	<div class="flex items-center gap-3">
		<span class="text-xs text-muted-foreground">
			{#if karaokeAvailability.reason}
				{t(`karaoke.unavailable.${karaokeAvailability.reason}`)}
			{:else if karaokeAvailability.processor === 'gpu'}
				{t('karaoke.settings.processor_gpu')}
			{:else if karaokeAvailability.processor === 'cpu'}
				{t('karaoke.settings.processor_cpu')}
			{:else}
				{t('karaoke.settings.not_started')}
			{/if}
		</span>
		{#if karaokeAvailability.reason === 'vc_runtime'}
			<Button variant="outline" size="sm" onclick={() => api.openExternal(api.VC_REDIST_URL)}>
				{t('karaoke.settings.get_vc_redist')}
			</Button>
		{/if}
	</div>
{/snippet}

{#snippet karaokeCreditControl()}
	<Button variant="outline" size="sm" onclick={() => api.openExternal(UVR_URL)}>
		{t('karaoke.consent.credit_link')}
	</Button>
{/snippet}

{#snippet karaokeCacheLimitControl()}
	<Select.Root
		type="single"
		value={String(karaokeCacheLimit)}
		onValueChange={setKaraokeCacheLimit}
	>
		<Select.Trigger class="w-40 shrink-0" aria-label={t('karaoke.settings.cache_limit')}>
			<span class="flex-1 truncate text-left">
				{karaokeCacheOptions.find((o) => o.value === String(karaokeCacheLimit))?.label ?? `${karaokeCacheLimit} MB`}
			</span>
		</Select.Trigger>
		<Select.Content>
			{#each karaokeCacheOptions as opt (opt.value)}
				<Select.Item value={opt.value} label={opt.label}>{opt.label}</Select.Item>
			{/each}
		</Select.Content>
	</Select.Root>
{/snippet}

{#snippet karaokeCacheUsedControl()}
	<div class="flex items-center gap-3">
		<span class="text-xs text-muted-foreground">
			{formatCacheSize(karaokeCacheBytes)}
		</span>
		{@render karaokeClearButton()}
	</div>
{/snippet}

{#snippet karaokeClearButton(small = false)}
	<Button
		variant={clearCacheConfirm ? 'destructive' : 'outline'}
		size={small ? 'xs' : 'sm'}
		class={small ? 'h-5 px-2' : ''}
		onclick={clearKaraokeCache}
	>
		{clearCacheConfirm ? t('karaoke.settings.clear_confirm') : t('karaoke.settings.clear')}
	</Button>
{/snippet}
