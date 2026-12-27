// Whether the user is subscribed to an artist of their own files, who has a name and no channel.
import * as api from './api';
import { nameKey } from './namekey';

let keys = $state.raw<ReadonlySet<string> | null>(null);
let started = false;

function read() {
	void api.followedNames().then(
		(names) => (keys = new Set(names.map(nameKey).filter(Boolean))),
		() => {}
	);
}

/** Known from the first card that asks on, and kept right as it changes here or on another device. */
export function watchFollowed(): void {
	if (started) return;
	started = true;
	read();
	void api.onFollowsRead(read);
	void api.onFollowed(read);
	// A follow tapped here is told as a change of taste.
	void api.onHiddenChanged(read);
}

/** `undefined` until it is known. */
export const isFollowed = (name: string): boolean | undefined => keys?.has(nameKey(name));
