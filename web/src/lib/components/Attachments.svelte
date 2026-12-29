<script lang="ts">
	import { api, call, upload, type ApiError, type Schemas } from '#lib/api/index.ts';
	import { confirm } from '#lib/confirm.svelte.ts';
	import { formatDay, isoDay } from '#lib/dates.ts';
	import { t } from '#lib/i18n.svelte.ts';
	import { toast } from '#lib/toast.svelte.ts';
	import Field from './Field.svelte';

	type Attachment = Schemas['Attachment'];

	let {
		attachments,
		path,
		editable,
		booked,
		onchange
	}: {
		attachments: Attachment[];
		/** Where a new attachment is posted, such as `/api/receipts/3/attachments`. */
		path: string;
		editable: boolean;
		/** Once its record is booked an attachment is only replaced, never deleted. */
		booked: boolean;
		onchange: (attachments: Attachment[]) => void;
	} = $props();

	const types = 'application/pdf,image/jpeg,image/png,image/webp';
	const date = (at: number) => formatDay(isoDay(new Date(at * 1000)), { dateStyle: 'medium' });
	const current = $derived(attachments.filter((a) => a.replaced_by == null));
	const superseded = $derived(attachments.filter((a) => a.replaced_by != null));

	let label = $state('');
	let file = $state<File>();
	let error = $state<ApiError>();
	let listError = $state<string>();
	let earlier = $state(false);
	let adding = $state(false);

	async function send(target: string, form: FormData) {
		const result = await upload<Attachment[]>('POST', target, form);
		if (result.data) {
			onchange(result.data);
			toast(t('app.saved'));
		}
		return result.error;
	}

	function close() {
		label = '';
		file = undefined;
		error = undefined;
		adding = false;
	}

	async function add(event: SubmitEvent) {
		event.preventDefault();
		const form = new FormData();
		if (file) form.append('file', file);
		form.append('label', label);
		error = await send(path, form);
		if (!error) close();
	}

	let replaceInput = $state<HTMLInputElement>();
	let replacing = $state<Attachment>();

	function chooseReplacement(attachment: Attachment) {
		replacing = attachment;
		replaceInput?.click();
	}

	async function replace(event: Event) {
		const target = event.currentTarget as HTMLInputElement;
		const chosen = target.files?.[0];
		target.value = '';
		const attachment = replacing;
		if (!chosen || !attachment) return;
		const question = { text: t('attachments.replace_confirm', { label: attachment.label }), action: t('attachments.replace') };
		if (!(await confirm(question))) return;
		const form = new FormData();
		form.append('file', chosen);
		const failed = await send(`/api/attachments/${attachment.id}/replace`, form);
		listError = failed && (failed.fields?.file ? `field.${failed.fields.file}` : failed.message);
	}

	function versions(attachment: Attachment) {
		let count = 0;
		for (let a = attachment; a.replaces != null; count++) {
			const previous = attachments.find((b) => b.id === a.replaces);
			if (!previous) break;
			a = previous;
		}
		return count;
	}

	async function remove(attachment: Attachment) {
		const count = versions(attachment);
		const text = t(count ? 'attachments.delete_confirm_versions' : 'attachments.delete_confirm', { label: attachment.label, count });
		if (!(await confirm({ text, action: t('app.delete'), danger: true }))) return;
		const result = await call(api.DELETE('/api/attachments/{id}', { params: { path: { id: attachment.id } } }));
		listError = result.error?.message;
		if (result.data) onchange(result.data);
	}

	function replacedOn(attachment: Attachment) {
		const next = attachments.find((a) => a.id === attachment.replaced_by);
		return next ? date(next.added_at) : '';
	}
</script>

{#snippet entry(a: Attachment, meta: string)}
	{#if a.file_deleted_at}
		<span>{a.label}</span>
		<small class="muted">{t('retention.file_deleted', { date: date(a.file_deleted_at) })}</small>
	{:else}
		<a href="/api/attachments/{a.id}/file" target="_blank" rel="noopener">{a.label}</a>
		<small class="muted">{meta}</small>
	{/if}
{/snippet}

<div class="stack">
	{#if current.length}
		<ul class="attachments">
			{#each current as a (a.id)}
				<li>
					{@render entry(a, [
						t('attachments.added', { date: date(a.added_at) }),
						a.added_by,
						a.replaces != null ? t('attachments.new_version') : null
					].filter(Boolean).join(' · '))}
					{#if editable}
						<span class="push">
							<button class="ghost" onclick={() => chooseReplacement(a)}>{t('attachments.replace')}</button>
							{#if !booked}<button class="ghost" onclick={() => remove(a)}>{t('app.delete')}</button>{/if}
						</span>
					{/if}
				</li>
			{/each}
		</ul>
	{:else}
		<p class="muted">{t('attachments.none')}</p>
	{/if}

	{#if superseded.length}
		<div>
			<button type="button" class="ghost" aria-expanded={earlier} onclick={() => (earlier = !earlier)}>
				{earlier ? t('attachments.hide_earlier') : t('attachments.show_earlier', { count: superseded.length })}
			</button>
		</div>
		{#if earlier}
			<ul class="attachments earlier">
				{#each superseded as a (a.id)}
					<li>{@render entry(a, t('attachments.replaced_on', { date: replacedOn(a) }))}</li>
				{/each}
			</ul>
		{/if}
	{/if}

	{#if editable}
		<input type="file" hidden accept={types} bind:this={replaceInput} onchange={replace} />
		{#if adding}
			<form class="add" onsubmit={add}>
				<Field label={t('attachments.label')} error={error?.fields?.label}>
					<input bind:value={label} placeholder={t('attachments.label_hint')} />
				</Field>
				<Field label={t('attachments.file')} error={error?.fields?.file}>
					<input
						type="file"
						accept={types}
						onchange={(e) => (file = (e.currentTarget as HTMLInputElement).files?.[0])}
					/>
				</Field>
				<button class="primary">{t('attachments.add')}</button>
				<button type="button" class="ghost" onclick={close}>{t('app.cancel')}</button>
			</form>
			<small class="muted">{t(booked ? 'attachments.booked_note' : 'attachments.note')}</small>
			{#if error && !error.fields}<p class="alert" role="alert">{t(error.message)}</p>{/if}
		{:else}
			<div><button type="button" class="ghost" onclick={() => (adding = true)}>{t('attachments.add_more')}</button></div>
		{/if}
		{#if listError}<p class="alert" role="alert">{t(listError)}</p>{/if}
	{/if}
</div>

<style>
	.attachments {
		list-style: none;
		margin: 0;
		padding: 0;
		display: grid;
		gap: 0.375rem;
	}
	.attachments li {
		display: flex;
		flex-wrap: wrap;
		gap: 0.25rem 0.75rem;
		align-items: center;
	}
	.earlier {
		opacity: 0.8;
	}
	.push {
		margin-left: auto;
		display: flex;
		gap: 0.25rem;
	}
	.add {
		display: flex;
		flex-wrap: wrap;
		gap: 0.75rem;
		align-items: end;
	}
	.add :global(label) {
		flex: 1 1 14rem;
	}
</style>
