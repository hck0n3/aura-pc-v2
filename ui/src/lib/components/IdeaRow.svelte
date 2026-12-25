<script lang="ts">
	// The ideas of "Ask for music" as a strip of photos. With `selected`, the one pointed at grows and
	// carries the play badge: its photo is the one behind the page.
	import { scallop } from '$lib/homehero';
	import { thumb } from '$lib/thumb';

	export interface IdeaCard {
		key: string;
		text: string;
		photo?: string;
	}
	let {
		cards,
		selected,
		onselect,
		onpick
	}: {
		cards: IdeaCard[];
		selected?: string;
		onselect?: (key: string) => void;
		onpick: (text: string) => void;
	} = $props();

	const badge = scallop();
	/** Under the photo, and all there is of an idea without one. */
	const COLORS = ['#7a2a6b', '#1f5f9e', '#0d7a68', '#a3541a', '#5a3bc4', '#a82a4a', '#2b6f8f', '#7a6414'];
	/** Google crops around the faces when it is asked for the shape itself. */
	const portrait = (url: string) =>
		/=w\d+-h\d+-p/.test(url) ? url.replace(/=w\d+-h\d+/, '=w640-h440') : thumb(url, 440);
	let missed = $state<Record<string, true>>({});
</script>

<div class="flex items-end gap-3.5 overflow-x-auto p-1.5 [scrollbar-width:none]">
	{#each cards as card, i (card.key)}
		{@const color = COLORS[i % COLORS.length]}
		{@const on = card.key === selected}
		<button
			onclick={() => onpick(card.text)}
			onpointerenter={() => onselect?.(card.key)}
			onfocus={() => onselect?.(card.key)}
			style="background:linear-gradient(135deg, {color}, color-mix(in srgb, {color} 45%, #000))"
			class="group relative basis-0 cursor-pointer overflow-hidden rounded-2xl text-left text-white outline-none transition-[flex-grow,height,box-shadow] duration-300 focus-visible:ring-3 focus-visible:ring-ring {on
				? 'h-56 min-w-52 grow-[1.75] ring-3 ring-primary short:h-44'
				: `min-w-28 grow ${onselect ? 'h-48 short:h-36' : 'h-40 short:h-32'}`}"
		>
			{#if card.photo && !missed[card.photo]}
				<img
					src={portrait(card.photo)}
					alt=""
					draggable="false"
					onerror={() => (missed[card.photo!] = true)}
					class="absolute inset-0 h-full w-full object-cover transition-transform duration-500 group-hover:scale-105"
				/>
			{/if}
			<span class="absolute inset-0 bg-gradient-to-t from-black/80 via-black/25 via-45% to-transparent"
			></span>
			<span
				class="absolute inset-x-3.5 bottom-3.5 text-balance font-extrabold leading-tight tracking-tight {on
					? 'pr-16 text-xl'
					: 'text-[15px] xl:text-[17px]'}"
			>
				{card.text}
			</span>
			{#if on}
				<span class="absolute bottom-3 right-3 grid h-14 w-14 place-items-center text-primary-foreground">
					<svg viewBox="0 0 100 100" class="absolute inset-0 fill-primary" aria-hidden="true">
						<path d={badge} />
					</svg>
					<svg viewBox="0 0 24 24" class="relative ml-[5%] h-5.5 w-5.5 fill-current" aria-hidden="true">
						<path d="M6 4.2v15.6a1 1 0 0 0 1.5.87l13-7.8a1 1 0 0 0 0-1.74l-13-7.8A1 1 0 0 0 6 4.2Z" />
					</svg>
				</span>
			{/if}
		</button>
	{/each}
</div>
