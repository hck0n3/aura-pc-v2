<script lang="ts">
	// The artist's moving picture, over their photo: a silent loop that fades in once it can play and
	// leaves the photo alone in every other case. Put it inside the photo's own positioned box. It
	// only moves while somebody can see it.
	import { MediaQuery } from 'svelte/reactivity';
	import * as api from '$lib/api';
	import { loopUrl } from '$lib/loopurl';
	import { prefs } from '$lib/player.svelte';

	let {
		artist,
		load = api.animatedArtist,
		still = false,
		class: klass = 'object-[center_25%]'
	}: {
		/** What the discography says of them (`appleArtist`), once it is known. */
		artist?: string;
		/** Who has the video, asked again whenever `artist` changes. */
		load?: (artist: string) => Promise<ArrayBuffer>;
		/** Something is over the photo: hold the picture where it is. */
		still?: boolean;
		class?: string;
	} = $props();

	const reducedMotion = new MediaQuery('prefers-reduced-motion: reduce');
	const wanted = $derived(prefs.animatedCovers && !reducedMotion.current ? artist : undefined);

	let src = $state<string | null>(null);
	let ready = $state(false);
	let hidden = $state(document.hidden);
	let seen = $state(true);
	let video = $state<HTMLVideoElement>();

	$effect(() => {
		src = null;
		ready = false;
		if (!wanted) return;
		let gone = false;
		let url: string | undefined;
		// The still photo is the answer to a failure.
		load(wanted)
			.then(async (bytes) => {
				if (gone || !bytes.byteLength) return;
				url = await loopUrl(bytes);
				if (gone) URL.revokeObjectURL(url);
				else src = url;
			})
			.catch(() => {});
		return () => {
			gone = true;
			if (url) URL.revokeObjectURL(url);
		};
	});

	$effect(() => {
		if (!video) return;
		const watch = new IntersectionObserver(([e]) => (seen = e.isIntersecting));
		watch.observe(video);
		return () => watch.disconnect();
	});

	$effect(() => {
		if (!video) return;
		if (seen && !hidden && !still) video.play().catch(() => {});
		else video.pause();
	});
</script>

<svelte:document onvisibilitychange={() => (hidden = document.hidden)} />

{#if src}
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
