<script lang="ts">
	// A settings page a guest has no use for: the owner's accounts, devices and copies.
	import { t } from '$lib/i18n.svelte';
</script>

<div class="py-16 text-center">
	<p class="text-sm font-medium">{t('guest.not_available')}</p>
	<p class="mt-1.5 text-xs text-muted-foreground">{t('guest.not_available_hint')}</p>
</div>
