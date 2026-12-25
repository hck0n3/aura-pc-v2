<!-- The first screen after an update: what this version brings (`$lib/news.svelte`). -->
<script lang="ts">
	import * as Dialog from '$lib/components/ui/dialog/index.js';
	import { Button } from '$lib/components/ui/button/index.js';
	import { t } from '$lib/i18n.svelte';
	import { closeNews, news } from '$lib/news.svelte';
	import NewsList from './NewsList.svelte';
</script>

{#if news.shown}
	<Dialog.Root open onOpenChange={(open) => !open && closeNews()}>
		<Dialog.Content class="sm:max-w-lg">
			<Dialog.Header>
				<Dialog.Title>{t('news.title', { version: news.shown.version })}</Dialog.Title>
				<Dialog.Description>{t('news.updated')}</Dialog.Description>
			</Dialog.Header>
			<div class="max-h-[55vh] overflow-y-auto pr-2">
				<NewsList items={news.shown.items} />
			</div>
			<Dialog.Footer>
				<Button onclick={closeNews}>{t('news.ok')}</Button>
			</Dialog.Footer>
		</Dialog.Content>
	</Dialog.Root>
{/if}
