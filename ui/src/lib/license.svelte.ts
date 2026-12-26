// The license as the UI sees it. Rust decides (license.rs); this holds its last answer and the QR
// code on screen. The listeners live here and not in the screen, because activating the license is
// what closes the screen, and the phone's Google session arrives after that.
import * as api from './api';
import type { LicenseLinkCode, LicenseLinkEvent, LicenseSnapshot, LicenseStatus } from './api';
import { t } from './i18n.svelte';
import { auth, toast } from './player.svelte';

export const license = $state<{
	/** `null` until Rust answers, a moment after launch. */
	status: LicenseSnapshot | null;
	/** Opened from Settings, with the app already unlocked. */
	open: boolean;
	link: LicenseLinkCode | null;
	step: LicenseLinkEvent['step'] | 'connecting';
	from: string;
	/** What a phone sent is being applied, whichever code it answered. */
	importing: boolean;
	/** The phone that answered had no Google account to hand over, and this computer needs one. */
	phoneWithoutAccount: boolean;
	/** Why the last activation failed, whichever way it was tried. `no_license`: the phone had none. */
	problem: Exclude<LicenseStatus, 'active'> | 'no_license' | null;
	/** That attempt carried the email typed on the form. */
	problemWithEmail: boolean;
}>({
	status: null,
	open: false,
	link: null,
	step: 'connecting',
	from: '',
	importing: false,
	phoneWithoutAccount: false,
	problem: null,
	problemWithEmail: false
});

/** What the outcome of an activation does to the screen. */
export function settleActivation(status: LicenseStatus, email = ''): void {
	if (status === 'active') {
		license.problem = null;
		license.open = false;
		toast.success(t('license.activated'));
	} else {
		license.problem = status;
		license.problemWithEmail = !!email.trim();
	}
}

export async function newLinkCode(): Promise<void> {
	license.link = null;
	license.step = 'connecting';
	try {
		license.link = await api.licenseLinkStart();
	} catch {
		license.step = 'invalid';
	}
}

export function initLicense(): () => void {
	const subs = [
		api.onLicenseChanged((s) => (license.status = s)),
		api.onLicenseLink((e) => {
			// The outcome counts even with the screen gone; the rest is about the code on screen.
			if (e.step === 'received') {
				license.importing = true;
				license.phoneWithoutAccount = false;
				license.from = e.from ?? '';
			}
			if (e.step === 'done') {
				license.importing = false;
				license.phoneWithoutAccount = e.signedIn === undefined && !auth.account?.signedIn;
				if (e.license) settleActivation(e.license);
				else license.problem = 'no_license';
				if (e.signedIn) toast.success(t('toasts.signed_in'));
				else if (e.signedIn === false) toast.error(t('license.sign_in_failed'));
			}
			if (e.code !== license.link?.code) return;
			license.step = e.step;
			license.from = e.from ?? '';
		})
	];
	api.licenseStatus()
		.then((s) => (license.status ??= s))
		.catch((e) => toast.error(String(e)));
	return () => subs.forEach((u) => u.then((f) => f()));
}
