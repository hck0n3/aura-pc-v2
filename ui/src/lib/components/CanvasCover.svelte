<script module lang="ts">
	import * as api from '$lib/api';

	/** The last loop fetched, kept across songs: the next one is usually off the same album, and
	 *  the player view and theater mode show the same one. One at a time, so its bytes are let go
	 *  when another album takes over. */
	let held: { key: string; url: Promise<string | null> } | undefined;

	const keyOf = (now: api.NowPlaying) =>
		now.album ? `${now.artists}\n${now.album}` : now.videoId;

	function loopFor(now: api.NowPlaying): Promise<string | null> {
		const key = keyOf(now);
		if (held?.key === key) return held.url;
		held?.url.then((url) => url && URL.revokeObjectURL(url));
		const url = api
			.animatedCover({
				title: now.title,
				artists: now.artists,
				album: now.album ?? undefined,
				videoId: now.videoId,
				sharp: devicePixelRatio > 1
			})
			.then(blobUrl)
			.catch(() => null);
		held = { key, url };
		return url;
	}

	const blobUrl = (bytes: ArrayBuffer) =>
		bytes.byteLength ? URL.createObjectURL(new Blob([bytes], { type: 'video/mp4' })) : null;
</script>

<script lang="ts">
	// An album's animated cover, or the artist's moving picture for a song nobody has a cover of, over
	// the still one: a silent loop that fades in once it can play
	// and leaves the still cover alone in every other case. Put it inside the cover's own
	// positioned box. It only moves while music plays and somebody can see it.
	import { calm } from '$lib/calm.svelte';
	import { playback, prefs } from '$lib/player.svelte';

	let { visible = true, class: klass = 'rounded-2xl' }: { visible?: boolean; class?: string } =
		$props();

	const wanted = $derived(prefs.animatedCovers && !prefs.dataSaver && !calm.current);

	let src = $state<string | null>(null);
	let ready = $state(false);
	/** The playing song, once it is known to have no loop of its own. */
	let without = $state<string | null>(null);
	let hidden = $state(document.hidden);
	let video = $state<HTMLVideoElement>();

	$effect(() => {
		const now = playback.now;
		src = null;
		ready = false;
		without = null;
		// An episode's art is not an album cover, and a file on disk is not looked up online.
		if (!wanted || !visible || !now || now.isEpisode || api.isLocalId(now.videoId)) return;
		let gone = false;
		// Skipping through a queue should not ask for the cover of every song it passes.
		const wait = held?.key === keyOf(now) ? 0 : 700;
		const id = setTimeout(() => {
			loopFor(now).then((url) => {
				if (gone) return;
				src = url;
				if (!url) without = now.videoId;
			});
		}, wait);
		return () => {
			gone = true;
			clearTimeout(id);
		};
	});

	// Asked again when the still cover changes: it may be the artist's photo by then.
	$effect(() => {
		const id = without;
		if (!id || !playback.now?.thumbnail) return;
		let gone = false;
		let url: string | null = null;
		api
			.animatedStandIn(id, devicePixelRatio > 1)
			.then((bytes) => {
				if (!gone) src = url = blobUrl(bytes);
			})
			.catch(() => {});
		return () => {
			gone = true;
			if (!url) return;
			src = null;
			ready = false;
			URL.revokeObjectURL(url);
		};
	});

	$effect(() => {
		if (!video) return;
		if (visible && !hidden && !playback.paused) video.play().catch(() => {});
		else video.pause();
	});
</script>

<svelte:document onvisibilitychange={() => (hidden = document.hidden)} />

{#if src}
	<!-- A webview without the codec fires `error`: the still cover underneath is the answer. -->
	<video
		bind:this={video}
		{src}
		muted
		loop
		playsinline
		disablepictureinpicture
		preload="auto"
		aria-hidden="true"
		tabindex="-1"
		onplaying={() => (ready = true)}
		onerror={() => (src = null)}
		class="pointer-events-none absolute inset-0 size-full object-cover transition-opacity duration-700 {klass} {ready
			? 'opacity-100'
			: 'opacity-0'}"
	></video>
{/if}
