<script lang="ts">
	// Settings ▸ Devices: how this computer is linked to the user's other Aura devices, and the code
	// for the ones that don't share the license.
	import type { Snippet } from 'svelte';
	import { HugeiconsIcon } from '@hugeicons/svelte';
	import {
		ComputerIcon,
		Copy01Icon,
		SmartPhone01Icon,
		Tablet01Icon,
		Tv01Icon
	} from '@hugeicons/core-free-icons';
	import { Button } from '$lib/components/ui/button';
	import { Input } from '$lib/components/ui/input';
	import { Switch } from '$lib/components/ui/switch';
	import * as api from '$lib/api';
	import { copyText } from '$lib/clipboard';
	import { devices, otherDevices } from '$lib/devices.svelte';
	import { t } from '$lib/i18n.svelte';
	import { license } from '$lib/license.svelte';
	import { toast } from '$lib/player.svelte';

	let { settings }: { settings: Record<string, string> } = $props();

	const GROUP = 'mb-7 last:mb-1';
	const LABEL =
		'mb-2 px-1 text-[11px] font-semibold uppercase tracking-[0.08em] text-muted-foreground';
	const CARD = 'divide-y divide-border/60 overflow-hidden rounded-xl border bg-card';

	const status = $derived(devices.status);
	// The server never pairs a master key's devices on its own (`sync_identity` in license.rs).
	const master = $derived(!!license.status?.master);
	const statusText = $derived.by(() => {
		if (!status || status.connection === 'off') return t('settings.devices.off');
		if (status.connection === 'connecting') return t('settings.devices.connecting');
		return t(
			status.pairedBy === 'code'
				? 'settings.devices.connected_code'
				: 'settings.devices.connected_license'
		);
	});

	const library = $derived(devices.status?.library);
	const libraryText = $derived.by(() => {
		const hint = t('settings.devices.library_hint');
		if (!library || library.state === 'off') return hint;
		return `${hint} ${t(`settings.devices.library_${library.state}`)}`;
	});
	const resolve = (apply: boolean) =>
		api.deviceSyncResolve(apply).catch((e) => toast.error(String(e)));

	const iconOf = (kind: string) =>
		kind === 'pc' ? ComputerIcon : kind === 'tv' ? Tv01Icon : kind === 'tablet' ? Tablet01Icon : SmartPhone01Icon;

	function toggle(key: 'auto' | 'handoff' | 'library', on: boolean) {
		settings[`device_sync_${key}`] = on ? 'true' : 'false';
		api.deviceSyncConfigure({ [key]: on }).catch((e) => toast.error(String(e)));
	}
	const isOn = (key: string) => settings[`device_sync_${key}`] !== 'false';

	function rename(e: Event) {
		const name = (e.target as HTMLInputElement).value.trim();
		if (name !== status?.deviceName) {
			api.deviceSyncConfigure({ name }).catch((err) => toast.error(String(err)));
		}
	}

	let typed = $state('');
	async function join(e: SubmitEvent) {
		e.preventDefault();
		if (!typed.trim()) return;
		try {
			await api.deviceSyncSetCode(typed);
			typed = '';
		} catch {
			toast.error(t('devices.bad_code'));
		}
	}
	async function copyCode() {
		await copyText(status?.code ?? '');
		toast.success(t('devices.copied'));
	}
</script>

{#snippet row(o: { title: string; desc?: string; control?: Snippet; below?: Snippet })}
	<div data-setting-row class="px-4 py-3.5">
		<div class="flex items-center justify-between gap-6">
			<div class="min-w-0">
				<span class="text-sm font-medium">{o.title}</span>
				{#if o.desc}
					<p class="mt-1 max-w-prose text-xs leading-relaxed text-muted-foreground">{o.desc}</p>
				{/if}
			</div>
			{#if o.control}<div class="flex shrink-0 items-center gap-2">{@render o.control()}</div>{/if}
		</div>
		{#if o.below}<div class="mt-3">{@render o.below()}</div>{/if}
	</div>
{/snippet}

{#snippet dot()}
	<span
		class="size-2 rounded-full {status?.connection === 'connected' ? 'bg-primary' : 'bg-muted-foreground/40'}"
		aria-hidden="true"
	></span>
{/snippet}
{#snippet list()}
	<ul class="space-y-2">
		{#each otherDevices() as d (d.id)}
			<li class="flex items-center gap-2.5 text-sm">
				<HugeiconsIcon icon={iconOf(d.kind)} class="size-4 shrink-0 text-muted-foreground" />
				<span class="truncate">{d.name}</span>
			</li>
		{:else}
			<li class="text-xs text-muted-foreground">{t('devices.none')}</li>
		{/each}
	</ul>
{/snippet}
{#snippet autoSwitch()}<Switch checked={isOn('auto')} onCheckedChange={(v) => toggle('auto', v)} />{/snippet}
{#snippet handoffSwitch()}<Switch
		checked={isOn('handoff')}
		onCheckedChange={(v) => toggle('handoff', v)}
	/>{/snippet}
{#snippet librarySwitch()}<Switch
		checked={isOn('library')}
		onCheckedChange={(v) => toggle('library', v)}
	/>{/snippet}
{#snippet heldButtons()}
	<Button size="sm" variant="outline" onclick={() => resolve(false)}>
		{t('settings.devices.held_keep')}
	</Button>
	<Button size="sm" variant="destructive" onclick={() => resolve(true)}>
		{t('settings.devices.held_apply')}
	</Button>
{/snippet}
{#snippet nameInput()}
	<Input
		class="w-52"
		maxlength={40}
		value={status?.deviceName ?? ''}
		aria-label={t('settings.devices.name')}
		onchange={rename}
	/>
{/snippet}
{#snippet codeButton()}
	{#if status?.code}
		<Button size="sm" variant="outline" onclick={() => api.deviceSyncSetCode('')}>
			{t('settings.devices.code_leave')}
		</Button>
	{:else}
		<Button size="sm" variant="outline" onclick={() => api.deviceSyncNewCode()}>
			{t('settings.devices.code_create')}
		</Button>
	{/if}
{/snippet}
{#snippet codeCard()}
	<div class="flex items-center gap-5">
		{#if status?.qr}
			<!-- White in every theme: a dark QR on a dark page does not scan. -->
			<div class="size-36 shrink-0 overflow-hidden rounded-lg bg-white">
				<svg
					viewBox="0 0 {status.qr.side} {status.qr.side}"
					role="img"
					aria-label={t('settings.devices.code')}
					shape-rendering="crispEdges"
					class="size-full text-black"
				>
					<path d={status.qr.path} fill="currentColor" />
				</svg>
			</div>
		{/if}
		<div class="flex min-w-0 items-center gap-1">
			<span class="select-text font-mono text-sm font-semibold">{status?.code}</span>
			<Button variant="ghost" size="icon-sm" onclick={copyCode} aria-label={t('settings.devices.copy')}>
				<HugeiconsIcon icon={Copy01Icon} class="size-4" />
			</Button>
		</div>
	</div>
{/snippet}
{#snippet joinForm()}
	<form class="flex gap-2" onsubmit={join}>
		<Input
			class="font-mono"
			placeholder="XXXX-XXXX-XXXX-XXXX-XXXX"
			autocomplete="off"
			spellcheck={false}
			aria-label={t('settings.devices.code_join')}
			bind:value={typed}
		/>
		<Button type="submit" variant="outline" disabled={!typed.trim()}>{t('settings.devices.join')}</Button>
	</form>
{/snippet}

<section class={GROUP}>
	<h3 class={LABEL}>{t('settings.sections.devices')}</h3>
	<div data-settings-card class={CARD}>
		{@render row({
			title: t('settings.devices.status'),
			desc: statusText,
			control: dot,
			below: status?.connection === 'connected' ? list : undefined
		})}
		{@render row({ title: t('settings.devices.auto'), desc: t(master ? 'settings.devices.auto_master' : 'settings.devices.auto_hint'), control: autoSwitch })}
		{@render row({
			title: t('settings.devices.handoff'),
			desc: t('settings.devices.handoff_hint'),
			control: handoffSwitch
		})}
		{@render row({ title: t('settings.devices.library'), desc: libraryText, control: librarySwitch })}
		{#if library?.held}
			{@render row({
				title: t('settings.devices.held', { count: library.held }),
				desc: t('settings.devices.held_hint'),
				control: heldButtons
			})}
		{/if}
		{@render row({ title: t('settings.devices.name'), desc: t('settings.devices.name_hint'), control: nameInput })}
	</div>
</section>

<section class={GROUP}>
	<h3 class={LABEL}>{t('settings.sections.pair_code')}</h3>
	<div data-settings-card class={CARD}>
		{@render row({
			title: t('settings.devices.code'),
			desc: t(
				status?.code
					? 'settings.devices.code_hint'
					: master
						? 'settings.devices.code_none_master'
						: 'settings.devices.code_none'
			),
			control: codeButton,
			below: status?.code ? codeCard : undefined
		})}
		{@render row({
			title: t('settings.devices.code_join'),
			desc: t('settings.devices.code_join_hint'),
			below: joinForm
		})}
	</div>
</section>
