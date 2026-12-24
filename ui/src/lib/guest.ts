// Guest mode (Rust `guest.rs`): a throwaway profile, signed out and with nothing of the owner's.
// Which profile this is doesn't change while the app runs, since switching starts it again, so it is
// a constant: Rust leaves it in the window before the page loads.
import * as api from './api';

export const isGuest = (globalThis as { __auraGuest?: boolean }).__auraGuest === true;

/** Enter guest mode, or leave it. The app closes and opens again in the other profile. */
export const switchGuestMode = () => api.switchGuestMode(!isGuest, { ...localStorage });
