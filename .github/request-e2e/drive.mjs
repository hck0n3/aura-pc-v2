import { execSync } from 'node:child_process';
import { chromium } from 'playwright-core';

const mode = process.argv[2];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (...a) => console.log(`[${mode}]`, ...a);
const desktop = (name) => {
	try {
		execSync(
			`powershell -NoProfile -Command "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $b=[Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object Drawing.Bitmap $b.Width,$b.Height; [Drawing.Graphics]::FromImage($i).CopyFromScreen(0,0,0,0,$i.Size); $i.Save('out/${mode}-${name}.png')"`
		);
	} catch (e) {
		log('no screenshot', e.message.slice(0, 200));
	}
};

let browser;
for (let i = 0; i < 40 && !browser; i++) {
	await sleep(1000);
	browser = await chromium.connectOverCDP('http://127.0.0.1:9222').catch(() => null);
}
if (!browser) {
	log('no webview');
	desktop('nothing');
	process.exit(0);
}
const pages = () => browser.contexts().flatMap((c) => c.pages());
await sleep(8000);
log('pages', pages().map((p) => p.url()));
const page = pages().find((p) => /tauri\.localhost\/?($|\?|#|index)/.test(p.url())) ?? pages()[0];
page.on('console', (m) => log('console', m.type(), m.text().slice(0, 300)));
page.on('pageerror', (e) => log('pageerror', String(e).slice(0, 400)));
const invoke = (cmd, args) =>
	page
		.evaluate(([c, a]) => window.__TAURI_INTERNALS__.invoke(c, a).then((r) => ({ r }), (e) => ({ e: String(e) })), [cmd, args])
		.catch((e) => ({ e: 'evaluate: ' + e.message }));

log('secure', await page.evaluate(() => [isSecureContext, !!navigator.mediaDevices, navigator.language]));
await invoke('set_setting', { key: 'locale', value: 'es' });
await page.evaluate(() => (localStorage.aura_locale = 'es'));
const wait = async () => {
	for (let i = 0; i < 90; i++) {
		await sleep(500);
		const v = (await invoke('music_request')).r;
		if (v && v.phase.kind !== 'working') return v;
	}
	return null;
};
const said = (v) => v && { phase: v.phase.kind, title: v.found?.title, songs: v.found?.songs.length, first: v.found?.songs.slice(0, 3).map((s) => `${s.artists} - ${s.title}`) };

if (mode === 'granted') {
	for (const text of ['ponme salsa', 'bachata de romeo santos', 'para dormir', 'algo de bad bunny']) {
		log(text, 'asked:', JSON.stringify(await invoke('ask_for_music', { text, focus: 'all' })));
		log(text, JSON.stringify(said(await wait())));
	}
}

// The page itself. Without a license the UI shows only its screen, and nothing here plays.
await invoke('plugin:event|emit', { event: 'license-changed', payload: { state: 'active', entitled: true, demoDaysLeft: 3, keyHint: null } });
await sleep(1500);
desktop('home');
await page.evaluate(() => document.querySelector('a[href="/request"]')?.click());
await sleep(2500);
log('at', page.url());
desktop('request');
const text = () => page.evaluate(() => document.querySelector('main')?.innerText.slice(0, 700) ?? document.body.innerText.slice(0, 700));
if (mode === 'granted') {
	const field = page.locator('input[role=combobox]').first();
	await field.fill('cumbia para bailar').catch((e) => log('field', e.message.slice(0, 300)));
	await field.press('Enter').catch(() => {});
	log('typed', JSON.stringify(said(await wait())));
	await sleep(3000);
	desktop('typed');
	log('shows', await text());
}
log('model', JSON.stringify(await invoke('dictation_model')));
if (mode === 'granted') {
	log('download', JSON.stringify(await invoke('dictation_download')));
	for (let i = 0; i < 300; i++) {
		await sleep(1000);
		const m = (await invoke('dictation_model')).r;
		if (m?.kind !== 'downloading') {
			log('model', JSON.stringify(m));
			break;
		}
	}
	await sleep(1500);
}
await page.evaluate(() => {
	const b = [...document.querySelectorAll('form button[type=button][aria-pressed]')][0];
	b?.click();
});
for (const at of [2, 6, 12, 25]) {
	await sleep(at === 2 ? 2000 : 6000);
	log('voice', at, JSON.stringify(await page.evaluate(() => document.querySelector('input[role=combobox]')?.value)), await text());
	desktop(`voice-${at}`);
}
log('after the voice', JSON.stringify(said(await wait())));
process.exit(0);
