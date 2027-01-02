<script lang="ts">
	// The songs there are several files of, each with its copies side by side and the best one marked
	// (`own/twice.rs`). It shows where they are; it deletes nothing.
	import { page } from '$app/state';
	import { untrack } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Folder01Icon, PauseIcon, PlayIcon } from '@hugeicons/core-free-icons';
	import * as api from '$lib/api';
	import type { OwnCopy, OwnSource } from '$lib/api';
	import AuraLoader from '$lib/components/AuraLoader.svelte';
	import CoverFallback from '$lib/components/CoverFallback.svelte';
	import ErrorState from '$lib/components/ErrorState.svelte';
	import { coverMissed } from '$lib/cover';
	import { t } from '$lib/i18n.svelte';
	import { bytes, many, ownMusic, watchOwn } from '$lib/own.svelte';
	import { playback, playSong, toast } from '$lib/player.svelte';
	import { thumb } from '$lib/thumb';

	const PAGE = 40;
	const source = $derived<OwnSource>(page.url.searchParams.get('source') === 'cloud' ? 'cloud' : 'local');
	$effect(() => {
		const of = source;
		// Following it reads what it writes.
		return untrack(() => watchOwn(of));
	});

	let found = $state.raw<{ token: number; songs: number; extra: number } | null>(null);
	let songs = $state.raw<OwnCopy[][]>([]);
	let failed = $state('');
	/** How far down the list was asked for; what was deleted since is left out of `songs`. */
	let read = 0;
	let reading = false;
	let turn = 0;

	async function start(of: OwnSource) {
		const mine = ++turn;
		// Asked again after a change, as many as there were stay on screen.
		const upTo = Math.max(PAGE, read);
		try {
			const next = await api.ownTwice(of);
			const rows: OwnCopy[][] = [];
			for (let at = 0; at < Math.min(upTo, next.songs); at += PAGE)
				rows.push(...(await api.ownTwiceRows(next.token, at, at + PAGE)));
			if (mine !== turn) return;
			found = next;
			songs = rows;
			read = Math.ceil(upTo / PAGE) * PAGE;
			failed = '';
		} catch (e) {
			if (mine === turn && e !== api.OWN_STALE) failed = String(e);
			else if (mine === turn) start(of);
		}
	}
	$effect(() => {
		void ownMusic[source].stale;
		start(source);
	});

	let below = $state(false);
	async function more() {
		if (!found || reading || read >= found.songs) return;
		const mine = turn;
		reading = true;
		try {
			const rows = await api.ownTwiceRows(found.token, read, read + PAGE);
			if (mine !== turn) return;
			read += PAGE;
			songs = [...songs, ...rows];
		} catch {
			if (mine === turn) start(source);
		} finally {
			reading = false;
			if (below) requestAnimationFrame(more);
		}
	}
	function sentinel(node: HTMLElement) {
		const io = new IntersectionObserver(
			([e]) => {
				below = e.isIntersecting;
				if (below) more();
			},
			{ rootMargin: '900px 0px' }
		);
		io.observe(node);
		return () => io.disconnect();
	}

	const isOn = (c: OwnCopy) => playback.now?.videoId === c.song.video_id;
	function play(c: OwnCopy) {
		if (isOn(c)) api.togglePause().catch((e) => toast.error(String(e)));
		else playSong(c.song);
	}
	const show = (file: string) =>
		api.ownShowFile(file).catch(() => toast.error(t('own.twice.folder_failed')));
	const place = (folder: string) =>
		source === 'cloud' ? folder.replace(/^aura-onedrive/, 'OneDrive').replace(/^aura-dropbox/, 'Dropbox') : folder;
</script>

<div class="relative p-6">
	<div
		class="page-wash pointer-events-none absolute right-0 top-0 -z-10 h-[26rem]"
		style="background:radial-gradient(55% 90% at 10% 0%, color-mix(in srgb, var(--primary) 24%, transparent), transparent 70%)"
		aria-hidden="true"
	></div>
	<p class="text-xs font-bold uppercase tracking-[0.16em]">
		{source === 'cloud' ? t('own.cloud_kicker') : t('local.hero_title')}
	</p>
	{#if failed}
		<ErrorState message={failed} onRetry={() => start(source)} />
	{:else if !found}
		<div class="flex justify-center py-20"><AuraLoader class="h-8 w-8" /></div>
	{:else}
		<h1 class="mt-2 font-heading text-5xl font-black leading-[1.05] tracking-[-0.04em] xl:text-6xl">
			{!found.songs
				? t('own.twice.none')
				: found.songs === 1
					? t('own.twice.title_one')
					: t('own.twice.title', { count: many(found.songs) })}
		</h1>
		<p class="mt-3 max-w-2xl text-sm text-muted-foreground">
			{found.songs ? t('own.twice.extra', { size: bytes(found.extra) }) : t('own.twice.none_desc')}
		</p>
		<div class="mt-6 grid items-start gap-4 min-[62rem]:grid-cols-2">
			{#each songs as copies (copies[0].file)}
				{@const best = copies[0]}
				<article class="content-in flex flex-col gap-4 rounded-3xl border bg-card/60 p-4">
					<div class="flex items-center gap-3">
						<div class="h-16 w-16 shrink-0 overflow-hidden rounded-2xl bg-muted">
							{#if best.song.thumbnail}
								<img
									src={thumb(best.song.thumbnail, 200)}
									alt=""
									loading="lazy"
									draggable="false"
									class="h-full w-full object-cover"
									onerror={coverMissed}
								/>
							{:else}
								<CoverFallback />
							{/if}
						</div>
						<div class="min-w-0">
							<h2 class="text-base font-bold leading-tight [overflow-wrap:anywhere]">{best.song.title}</h2>
							<p class="mt-0.5 text-sm text-muted-foreground [overflow-wrap:anywhere]">
								{best.song.artists} · {t('own.twice.copies', { count: many(copies.length) })}
							</p>
						</div>
					</div>
					<ul class="grid flex-1 grid-cols-[repeat(auto-fit,minmax(11rem,1fr))] gap-2">
						{#each copies as copy, i (copy.file)}
							<li
								class="flex flex-col items-start gap-1.5 rounded-2xl border p-3 text-xs {i
									? 'bg-muted/40'
									: 'border-primary/60 bg-primary/12'}"
							>
								{#if copy.quality}
									<span
										class="rounded-md px-1.5 py-0.5 text-[0.6875rem] font-bold {i
											? 'bg-muted text-muted-foreground'
											: 'bg-primary/20 text-primary'}">{copy.quality}</span
									>
								{/if}
								<span class="font-semibold">
									{i ? t('own.twice.copy') : t('own.twice.best')}{copy.size ? ` · ${bytes(copy.size)}` : ''}
								</span>
								<span class="text-muted-foreground [overflow-wrap:anywhere]">{place(copy.folder)}</span>
								<span class="mt-auto flex gap-1 pt-1">
									<button
										class="flex h-8 w-8 cursor-pointer items-center justify-center rounded-full hover:bg-accent/20 {isOn(copy)
											? 'text-primary'
											: ''}"
										aria-label={t('own.twice.play')}
										title={t('own.twice.play')}
										onclick={() => play(copy)}
									>
										<HugeiconsIcon
											icon={PlayIcon}
											altIcon={PauseIcon}
											showAlt={isOn(copy) && !playback.paused}
											class="h-4 w-4"
										/>
									</button>
									{#if source === 'local'}
										<button
											class="flex h-8 w-8 cursor-pointer items-center justify-center rounded-full hover:bg-accent/20"
											aria-label={t('own.twice.folder')}
											title={t('own.twice.folder')}
											onclick={() => show(copy.file)}
										>
											<HugeiconsIcon icon={Folder01Icon} class="h-4 w-4" />
										</button>
									{/if}
								</span>
							</li>
						{/each}
					</ul>
				</article>
			{/each}
		</div>
		<div {@attach sentinel}></div>
	{/if}
</div>
