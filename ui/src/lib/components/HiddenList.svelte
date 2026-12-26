<script lang="ts">
	// Everything hidden with «Dislike», «Not interested» or «Less of this», each with its way back.
	import { Button } from '$lib/components/ui/button';
	import { hidden, unhide } from '$lib/hidden.svelte';
	import type { HiddenKind } from '$lib/api';
	import { t, type TranslationKey } from '$lib/i18n.svelte';

	/** A long group is folded, never cut: it would push the rest of the tab out of reach. */
	const PREVIEW = 5;
	const GROUPS: [HiddenKind, TranslationKey][] = [
		['song', 'hidden.groups.songs'],
		['artist', 'hidden.groups.artists'],
		['album', 'hidden.groups.albums'],
		['playlist', 'hidden.groups.playlists'],
		['soft_song', 'hidden.groups.soft_songs'],
		['soft_artist', 'hidden.groups.soft_artists']
	];

	let open = $state<Partial<Record<HiddenKind, boolean>>>({});
</script>

{#if !hidden.items.length}
	<p class="text-xs leading-relaxed text-muted-foreground">{t('hidden.empty')}</p>
{:else}
	<div class="flex flex-col gap-4">
		{#each GROUPS as [kind, title] (kind)}
			{@const rows = hidden.items.filter((i) => i.kind === kind)}
			{#if rows.length}
				<div class="flex flex-col gap-2">
					<p class="text-xs font-medium">{t(title)}</p>
					{#each open[kind] ? rows : rows.slice(0, PREVIEW) as row (row.id)}
						<div class="flex items-center justify-between gap-2 rounded-lg bg-muted/60 py-1.5 pr-1.5 pl-3">
							<div class="min-w-0">
								<p class="text-xs [overflow-wrap:anywhere]">{row.title ?? row.id}</p>
								{#if row.subtitle}
									<p class="truncate text-xs text-muted-foreground">{row.subtitle}</p>
								{/if}
							</div>
							<Button
								variant="ghost"
								size="sm"
								class="h-7 shrink-0 px-2 text-xs"
								onclick={() => unhide(row.kind, row.id)}
							>
								{t('hidden.undo')}
							</Button>
						</div>
					{/each}
					{#if rows.length > PREVIEW}
						<Button
							variant="ghost"
							size="sm"
							class="h-7 self-start px-2 text-xs"
							onclick={() => (open[kind] = !open[kind])}
						>
							{open[kind]
								? t('settings.playback.blocked_artists_show_less')
								: t('settings.playback.blocked_artists_show_all', { count: rows.length })}
						</Button>
					{/if}
				</div>
			{/if}
		{/each}
	</div>
{/if}
