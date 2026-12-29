// Guest mode (Rust `guest.rs`): a separate profile, signed out and with nothing of the owner's. There
// is a guest without memory, deleted on exit, and one with memory, kept for the next time.
// Which profile this is doesn't change while the app runs, since switching starts it again, so it is
// a constant: Rust leaves it in the window before the page loads.
import * as api from './api';

const profile = globalThis as { __auraGuest?: boolean; __auraGuestMemory?: boolean };
export const isGuest = profile.__auraGuest === true;
export const guestRemembers = profile.__auraGuestMemory === true;

/** Enter guest mode, with memory or without, or leave it. The app closes and opens again in the other profile. */
export const switchGuestMode = (remember = false) =>
	api.switchGuestMode(!isGuest, remember, { ...localStorage });
