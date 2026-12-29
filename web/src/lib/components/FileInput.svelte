<script lang="ts">
	import { t } from '#lib/i18n.svelte.ts';

	let {
		files = $bindable(),
		accept,
		multiple = false
	}: { files?: FileList; accept?: string; multiple?: boolean } = $props();

	let input = $state<HTMLInputElement>();
	const names = $derived([...(files ?? [])].map((f) => f.name).join(', '));

	$effect(() => {
		if (!files && input) input.value = '';
	});
</script>

<span class="picker">
	<button type="button" onclick={() => input?.click()}>
		{t(multiple ? 'file_input.choose_many' : 'file_input.choose')}
	</button>
	<span class={['name', { muted: !names }]}>{names || t('file_input.none')}</span>
	<input bind:this={input} type="file" hidden {accept} {multiple} bind:files />
</span>

<style>
	.picker {
		display: flex;
		align-items: center;
		gap: 0.75rem;
		min-height: var(--control);
		padding-right: 0.75rem;
		border: 1px dashed var(--border-strong);
		border-radius: var(--radius);
		background: var(--surface);
		min-width: 0;
	}
	.name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		min-width: 0;
	}
	button {
		flex: none;
		min-height: calc(var(--control) - 2px);
		border: none;
		border-right: 1px solid var(--border);
		border-radius: var(--radius) 0 0 var(--radius);
		background: var(--surface-2);
	}
</style>
