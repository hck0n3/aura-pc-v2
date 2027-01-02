<script lang="ts">
	// The search field plus its typeahead, from the first letter (typeahead.svelte.ts): the best match,
	// the completions and the artist's music under the input, laid out by SearchStage.
	//
	// Must live inside a <form>: Enter with nothing highlighted, and the "All results" row, fall
	// through to that form's onsubmit, which is where each caller decides what a full search means
	// (run it in place, or navigate to /search).
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import { Search01Icon } from '@hugeicons/core-free-icons';
	import { Input } from '$lib/components/ui/input';
	import { Skeleton } from '$lib/components/ui/skeleton';
	import ItemMenu from './ItemMenu.svelte';
	import SearchStage, { stageRows } from './SearchStage.svelte';
	import type { BrowseItem } from '$lib/api';
	import { learnFromSearch, openItem, playItem } from '$lib/browse';
	import { startRadio } from '$lib/player.svelte';
	import { stageOf } from '$lib/searchstage';
	import { MOD } from '$lib/shortcuts';
	import { Typeahead } from '$lib/typeahead.svelte';
	import { t } from '$lib/i18n.svelte';
	import { liquid } from '$lib/liquid';

	let {
		value = $bindable(''),
		placeholder = 'Search',
		inputClass = '',
		/** Panel geometry. Default matches the field on the search page; a narrow field wants
		 *  its own width, and one higher up has more room below. */
		panelClass = 'left-0 right-0 max-h-[calc(100vh-13rem-var(--bar,0px))]',
		onpick
	}: {
		value?: string;
		placeholder?: string;
		inputClass?: string;
		panelClass?: string;
		/** Fired after a row is taken (played or navigated) — for callers that dismiss themselves. */
		onpick?: () => void;
	} = $props();

	const found = new Typeahead(true);
	const stage = $derived(stageOf(found.items, found.page));
	const rows = $derived(stageRows(stage, found.queries));
	let open = $state(false);
	// Arrow-key row, an index into `rows`. -1 = none, so Enter submits the form. The mouse
	// never sets it.
	let active = $state(-1);
	// The row the right-click menu belongs to: whatever the pointer last entered. It lives outside
	// the panel and outlives it, because taking a menu action moves focus and closes the panel, and
	// a menu unmounted mid-click is a menu that does nothing.
	let ctxItem = $state<BrowseItem | null>(null);
	let root: HTMLDivElement;

	$effect(() => {
		// A row that moved is not the one the arrows were on.
		void rows;
		active = -1;
	});

	// Reads the element, not `value`: the binding lands on this same event and the order of the two
	// listeners is not ours to assume.
	function offer(input: HTMLInputElement) {
		found.type(input.value);
		open = !!input.value.trim();
	}

	// Deliberately no reopen-on-focus: rows preventDefault on mousedown, so the input keeps focus
	// after a row is taken, and the focus the window restores on regaining it would repaint the panel
	// over whatever is on screen by then, the now-playing view included (#124). Typing or clicking in
	// the field reopens it.
	function close() {
		found.clear();
		open = false;
		active = -1;
	}

	function choose(item: BrowseItem) {
		close();
		learnFromSearch(item);
		openItem(item); // a song plays, everything else opens its page
		onpick?.();
	}

	// The badge on the best match: the whole of it, without opening it.
	function play(item: BrowseItem) {
		close();
		learnFromSearch(item);
		if (item.kind === 'artist') startRadio('artist', item.id, item.title);
		else playItem(item);
		onpick?.();
	}

	// A completion runs as if it had been typed: it becomes the field's text and submits the form, so
	// each caller's own idea of a full search applies, the same as the "All results" row.
	function search(text: string) {
		value = text;
		close();
		root.closest('form')?.requestSubmit();
	}

	function onKeydown(e: KeyboardEvent) {
		if (e.key === 'Escape' && open) {
			e.preventDefault();
			close();
		} else if (e.key === 'Enter') {
			// Only a highlighted row is ours; a bare Enter is the caller's form submit.
			const row = rows[active];
			if (row) {
				e.preventDefault();
				if ('item' in row) choose(row.item);
				else search(row.text);
			} else {
				close();
			}
		} else if ((e.key === 'ArrowDown' || e.key === 'ArrowUp') && rows.length) {
			e.preventDefault();
			open = true;
			const n = rows.length;
			active = e.key === 'ArrowDown' ? (active + 1) % n : (active <= 0 ? n : active) - 1;
		}
	}
</script>

<!-- Rows preventDefault on mousedown, so focus never leaves the input while one is being clicked:
     anything that reaches focusout is a real move away from the field. -->
<!-- data-ctx: right-clicking a row opens that item's menu at the pointer (see `ctxHost`). The host
     is this whole block, but the input inside it keeps WebKit's own menu (`wantsNative`). -->
<div
	bind:this={root}
	class="relative w-full min-w-0"
	data-ctx
	onfocusout={(e) => {
		if (!e.currentTarget.contains(e.relatedTarget as Node | null)) close();
	}}
>
	<Input
		bind:value
		{placeholder}
		class="pr-16 {inputClass}"
		autocomplete="off"
		role="combobox"
		aria-expanded={open}
		aria-controls="search-suggest"
		oninput={(e: Event & { currentTarget: HTMLInputElement }) => offer(e.currentTarget)}
		onclick={(e: MouseEvent & { currentTarget: HTMLInputElement }) => offer(e.currentTarget)}
		onkeydown={onKeydown}
	/>
	<!-- Advertises the palette, which searches the same thing from anywhere in the app
	     (shortcuts.ts). Out of the way once there is a query to read, and never a click target:
	     the field behind it is the target. -->
	{#if !value}
		<kbd
			class="pointer-events-none absolute right-2.5 top-1/2 -translate-y-1/2 rounded border bg-muted px-1.5 py-0.5 font-mono text-[0.625rem] font-medium tracking-wide text-muted-foreground"
		>
			{MOD}K
		</kbd>
	{/if}
	{#if open}
		<div
			id="search-suggest"
			role="listbox"
			aria-label={t('a11y.search_preview')}
			data-glass
			{@attach liquid}
			class="absolute top-full z-50 mt-2 flex flex-col overflow-hidden rounded-3xl border bg-popover text-popover-foreground shadow-xl animate-in fade-in-0 zoom-in-95 duration-150 {panelClass}"
		>
			{#if found.loading && !rows.length}
				{#each Array(4) as _, i (i)}
					<div class="flex items-center gap-3 px-3 py-2">
						<Skeleton class="h-10 w-10 shrink-0 rounded-md" />
						<div class="min-w-0 flex-1">
							<Skeleton class="h-3 w-40 rounded" />
							<Skeleton class="mt-2 h-2.5 w-24 rounded" />
						</div>
					</div>
				{/each}
			{:else if !rows.length}
				<div class="px-4 py-3 text-sm text-muted-foreground">{t('common.nothing_quick')}</div>
			{:else}
				<SearchStage
					{found}
					{stage}
					{active}
					onchoose={choose}
					onplay={play}
					onsearch={search}
					onhover={(item) => {
						// The pointer takes over from the arrow keys but never arms Enter: hovering a row on
						// the way to the field left it highlighted, and Enter played it instead of searching
						// (#334). Hover shows through `hover:` alone.
						active = -1;
						if (item) ctxItem = item;
					}}
				/>
			{/if}
			<!-- Submits the enclosing form, which is where each caller decides what "all results" does.
			     Explicitly, not type="submit": closing the panel unmounts this button mid-click, and a
			     submit button removed from the DOM before the click completes never submits (#125). -->
			<button
				type="button"
				class="flex w-full shrink-0 cursor-pointer items-center gap-2 border-t bg-muted/30 px-5 py-2.5 text-left text-xs font-medium text-muted-foreground transition-colors hover:text-foreground"
				onmousedown={(e) => e.preventDefault()}
				onmouseenter={() => (active = -1)}
				onclick={(e) => {
					e.currentTarget.form?.requestSubmit();
					close();
				}}
			>
				<HugeiconsIcon icon={Search01Icon} class="h-3.5 w-3.5" />
				{t('common.all_results_for', { query: value.trim() })}
			</button>
		</div>
	{/if}
	<!-- Outside the panel, and with no visible trigger: a row is too small for a hover-only ⋯, and
	     this one only ever opens from a right-click. -->
	{#if ctxItem}
		<ItemMenu item={ctxItem} triggerClass="hidden" />
	{/if}
</div>
