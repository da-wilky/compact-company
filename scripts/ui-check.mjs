// Screenshots every screen at desktop and phone width in light and dark, and fails on horizontal
// overflow and browser errors. Usage: ui-check.mjs <server> <chromium> [out-dir]
import { spawn } from 'node:child_process';
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const [serverBin, chromiumBin, outArg = 'ui-check'] = process.argv.slice(2);
if (!serverBin || !chromiumBin) {
	console.error('usage: ui-check.mjs <server> <chromium> [out-dir]');
	process.exit(2);
}
const out = resolve(outArg);
mkdirSync(out, { recursive: true });

const widths = { desktop: { width: 1280, height: 800, mobile: false }, phone: { width: 390, height: 844, mobile: true } };
const themes = ['light', 'dark'];
const failures = [];
const work = mkdtempSync(join(tmpdir(), 'ui-check-'));
const children = [];

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function freePort() {
	return new Promise((done) => {
		const probe = createServer().listen(0, '127.0.0.1', () => {
			const { port } = probe.address();
			probe.close(() => done(port));
		});
	});
}

function start(bin, args, onLine) {
	const child = spawn(bin, args, { stdio: ['ignore', 'pipe', 'pipe'] });
	children.push(child);
	for (const stream of [child.stdout, child.stderr]) {
		let rest = '';
		stream.on('data', (chunk) => {
			const lines = (rest + chunk).split('\n');
			rest = lines.pop();
			lines.forEach(onLine);
		});
	}
	return child;
}

async function until(what, check, timeout = 15000) {
	const end = Date.now() + timeout;
	while (Date.now() < end) {
		const value = await check();
		if (value) return value;
		await sleep(100);
	}
	throw new Error(`timed out waiting for ${what}`);
}

class Cdp {
	#ws;
	#next = 1;
	#pending = new Map();
	#listeners = new Map();

	static async connect(url) {
		const cdp = new Cdp();
		cdp.#ws = new WebSocket(url);
		await new Promise((ok, fail) => {
			cdp.#ws.onopen = ok;
			cdp.#ws.onerror = fail;
		});
		cdp.#ws.onmessage = ({ data }) => {
			const msg = JSON.parse(data);
			if (msg.id) {
				const { ok, fail } = cdp.#pending.get(msg.id);
				cdp.#pending.delete(msg.id);
				msg.error ? fail(new Error(msg.error.message)) : ok(msg.result);
			} else {
				(cdp.#listeners.get(msg.method) ?? []).forEach((f) => f(msg.params));
			}
		};
		return cdp;
	}

	send(method, params = {}) {
		const id = this.#next++;
		this.#ws.send(JSON.stringify({ id, method, params }));
		return new Promise((ok, fail) => this.#pending.set(id, { ok, fail }));
	}

	on(method, f) {
		this.#listeners.set(method, [...(this.#listeners.get(method) ?? []), f]);
	}

	close() {
		this.#ws.close();
	}
}

try {
	const port = await freePort();
	const origin = `http://localhost:${port}`;
	// the provider is only contacted once someone signs in through it, so a made-up one shows its buttons
	writeFileSync(join(work, 'oidc-secret'), 'secret');
	writeFileSync(
		join(work, 'config.toml'),
		`listen = "127.0.0.1:${port}"\npublic_url = "${origin}"\ndata_dir = "${join(work, 'data')}"\n` +
			`[oidc]\nissuer = "https://id.example.com/realms/example"\nclient_id = "compact-company"\n` +
			`client_secret_file = "${join(work, 'oidc-secret')}"\nname = "Keycloak"\n`
	);
	let setupLink;
	start(serverBin, ['serve', '--config', join(work, 'config.toml')], (line) => {
		const found = line.match(/(http\S+setup#\S+)/);
		if (found) setupLink = found[1];
	});
	await until('the setup link', () => setupLink);

	const debugPort = await freePort();
	start(
		chromiumBin,
		[
			'--headless=new',
			`--remote-debugging-port=${debugPort}`,
			`--user-data-dir=${join(work, 'profile')}`,
			'--no-first-run',
			'--no-default-browser-check',
			'about:blank'
		],
		() => {}
	);
	const target = await until('Chromium', async () => {
		try {
			const pages = await (await fetch(`http://127.0.0.1:${debugPort}/json/list`)).json();
			return pages.find((p) => p.type === 'page');
		} catch {
			return undefined;
		}
	});
	const cdp = await Cdp.connect(target.webSocketDebuggerUrl);

	let errors = [];
	cdp.on('Runtime.exceptionThrown', ({ exceptionDetails }) =>
		errors.push(exceptionDetails.exception?.description ?? exceptionDetails.text)
	);
	cdp.on('Runtime.consoleAPICalled', ({ type, args }) => {
		if (type === 'error') errors.push(args.map((a) => a.value ?? a.description).join(' '));
	});
	cdp.on('Log.entryAdded', ({ entry }) => {
		if (entry.level === 'error') errors.push(`${entry.text} ${entry.url ?? ''}`.trim());
	});
	await cdp.send('Page.enable');
	await cdp.send('Runtime.enable');
	await cdp.send('Log.enable');
	await cdp.send('WebAuthn.enable');
	await cdp.send('WebAuthn.addVirtualAuthenticator', {
		options: {
			protocol: 'ctap2',
			transport: 'internal',
			hasResidentKey: true,
			hasUserVerification: true,
			isUserVerified: true,
			automaticPresenceSimulation: true
		}
	});

	const evaluate = async (expression) => {
		const { result, exceptionDetails } = await cdp.send('Runtime.evaluate', {
			expression,
			awaitPromise: true,
			returnByValue: true
		});
		if (exceptionDetails) throw new Error(`${expression}: ${exceptionDetails.text}`);
		return result.value;
	};
	const settle = () =>
		evaluate('document.fonts.ready.then(() => new Promise((r) => setTimeout(r, 500)))');

	async function view(width, theme) {
		const { width: w, height, mobile } = widths[width];
		await cdp.send('Emulation.setDeviceMetricsOverride', { width: w, height, deviceScaleFactor: 1, mobile });
		await cdp.send('Emulation.setTouchEmulationEnabled', { enabled: mobile });
		await cdp.send('Emulation.setEmulatedMedia', {
			features: [{ name: 'prefers-color-scheme', value: theme }]
		});
	}

	async function open(url) {
		await cdp.send('Page.navigate', { url: 'about:blank' });
		const loaded = new Promise((done) => cdp.on('Page.loadEventFired', done));
		await cdp.send('Page.navigate', { url });
		await loaded;
		await until(`${url} to render`, () => evaluate("!!document.querySelector('main')"));
		await settle();
	}

	async function shoot(name, width, theme) {
		const overflow = await evaluate('document.documentElement.scrollWidth - innerWidth');
		if (overflow > 0) failures.push(`${name} ${width} ${theme}: ${overflow}px horizontal overflow`);
		const { cssContentSize } = await cdp.send('Page.getLayoutMetrics');
		const { data } = await cdp.send('Page.captureScreenshot', {
			format: 'png',
			captureBeyondViewport: true,
			clip: { x: 0, y: 0, width: widths[width].width, height: Math.ceil(cssContentSize.height), scale: 1 }
		});
		writeFileSync(join(out, `${name}-${width}-${theme}.png`), Buffer.from(data, 'base64'));
	}

	// the tab names the page before the app, and no text but code calls the app by its code name
	async function named(name) {
		const title = await evaluate('document.title');
		if (!/^.+ · Compact Company$/.test(title)) failures.push(`${name}: tab title "${title}"`);
		const codeName = await evaluate(`(() => {
			const body = document.body.cloneNode(true);
			body.querySelectorAll('code, pre').forEach((e) => e.remove());
			return body.innerText.includes('compact-company');
		})()`);
		if (codeName) failures.push(`${name}: shows "compact-company"`);
	}

	// every screen at every size and theme; `prepare` brings the page into the state to show
	async function screen(name, url, prepare = async () => {}, only = Object.keys(widths)) {
		for (const width of only) {
			for (const theme of themes) {
				await view(width, theme);
				errors = [];
				await open(url);
				await prepare();
				await settle();
				await shoot(name, width, theme);
				for (const error of errors) failures.push(`${name} ${width} ${theme}: ${error}`);
				if (width === only[0] && theme === themes[0]) await named(name);
			}
		}
	}

	const fill = (pairs) =>
		evaluate(`(() => {
			for (const [selector, value] of ${JSON.stringify(pairs)}) {
				const el = document.querySelector(selector);
				el.value = value;
				el.dispatchEvent(new Event('input', { bubbles: true }));
			}
		})()`);
	const click = (selector) => evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);

	await screen('setup', setupLink);

	await view('desktop', 'light');
	await open(setupLink);
	await fill([
		['form input:not([type])', 'Erika Muster'],
		['form label:nth-of-type(2) input', 'Laptop']
	]);
	await click('form button.primary');
	await until('the owner to be signed in', () => evaluate("location.pathname === '/' && !!document.querySelector('.shell')"));

	await open(`${origin}/business`);
	await fill([
		['form section:first-of-type label:nth-of-type(1) input', 'Beispiel GmbH'],
		['form section:first-of-type label:nth-of-type(2) input', 'Hauptstraße 1'],
		['form section:first-of-type label:nth-of-type(3) input', '12345'],
		['form section:first-of-type label:nth-of-type(4) input', 'Musterstadt'],
		['form section:nth-of-type(2) label:nth-of-type(1) input', '201/123/45678']
	]);
	await click('form button.primary');
	await settle();

	// seeds data through the API with the session's own CSRF token
	const api = (method, path, body) =>
		evaluate(`(async () => {
			const { csrf_token } = await (await fetch('/api/session')).json();
			const response = await fetch(${JSON.stringify(path)}, {
				method: ${JSON.stringify(method)},
				headers: { 'content-type': 'application/json', 'x-csrf-token': csrf_token },
				body: ${JSON.stringify(body === undefined ? null : JSON.stringify(body))}
			});
			return response.status === 204 ? null : response.json();
		})()`);
	// e-invoices need a seller identifier when there is no VAT ID or register number
	const { values: business } = await api('GET', '/api/business');
	await api('PUT', '/api/business', { ...business, seller_identifier: 'DE123456789-00001' });
	const krume = await api('POST', '/api/customers', {
		name: 'Bäckerei Krume',
		language: 'de',
		email: 'info@krume.example',
		addresses: [
			{ street: 'Brotgasse 3', postcode: '12345', city: 'Musterstadt' },
			{ label: 'Steuerbüro', street: 'c/o Steuerbüro Lind\nAm Ring 4', postcode: '12345', city: 'Musterstadt', email: 'krume@lind.example' }
		],
		contacts: [
			{ salutation: 'ms', first_name: 'Erika', last_name: 'Krume', role: 'Inhaberin', email: 'erika@krume.example', phone: '+49 341 123456' },
			{ last_name: 'Lind', role: 'Buchhaltung', mobile: '+49 171 1234567', note: 'Dienstags erreichbar' }
		],
		hourly_rate: 8500
	});
	const zurich = await api('POST', '/api/customers', { name: 'Atelier Zürich', language: 'en', currency: 'CHF', hourly_rate: 12000 });
	const relaunch = await api('POST', '/api/projects', { customer_id: krume.id, name: 'Website-Relaunch', hourly_rate: 9000 });
	await api('POST', '/api/projects', { customer_id: krume.id, name: 'Wartung', billable: false });
	const portal = await api('POST', '/api/projects', { customer_id: zurich.id, name: 'Kundenportal' });
	await api('POST', '/api/activities', { name: 'Beratung', rates: [{ currency: 'EUR', minor: 12000 }, { currency: 'CHF', minor: 15000 }] });
	const todos = [];
	for (const [project, title, status_id, priority, due_date] of [
		[relaunch, 'Impressum und Datenschutz prüfen', 1, 'high', '2026-01-08'],
		[relaunch, 'Fotos der Filialen einsammeln', 1, 'normal', '2030-11-14'],
		[portal, 'Angebot Wartungsvertrag vorbereiten', 1, 'low', null],
		[relaunch, 'Startseite überarbeiten', 2, 'high', '2030-11-12'],
		[portal, 'Sendungsverfolgung an die API anbinden', 2, 'normal', null],
		[relaunch, 'Freigabe der Texte durch die Kundin', 3, 'normal', null],
		[relaunch, 'Domain umziehen', 4, 'normal', null]
	]) {
		todos.push(await api('POST', '/api/todos', { project_id: project.id, title, status_id, priority, due_date, assignee_id: 1 }));
	}
	await api('POST', `/api/todos/${todos[3].id}/comments`, { body: 'Entwurf steht, Bilder fehlen noch.' });
	const earlier = Math.floor(Date.now() / 1000) - 4 * 3600;
	await api('POST', '/api/time', { project_id: relaunch.id, todo_id: todos[0].id, started_at: earlier - 5400, ended_at: earlier - 1800 });
	await api('POST', '/api/time', { project_id: portal.id, description: 'Abstimmung Texte', started_at: earlier, ended_at: earlier + 2700, billable: false });
	await api('POST', '/api/timers', { project_id: relaunch.id, todo_id: todos[3].id });
	await api('POST', '/api/timers', { project_id: portal.id, description: 'Telefonat' });

	const quote = await api('POST', '/api/documents', {
		kind: 'quote',
		customer_id: krume.id,
		project_id: relaunch.id,
		title: 'Relaunch der Website',
		intro: 'Vielen Dank für Ihre Anfrage. Gerne bieten wir an:',
		lines: [
			{ description: 'Konzeption und Gestaltung', quantity: '12', unit: 'hour', project_id: relaunch.id },
			{ description: 'Hosting (12 Monate)', quantity: '12', unit: 'month', unit_price: 1500 }
		]
	});
	await api('POST', `/api/documents/${quote.id}/issue`);
	// a second accepted quote with no invoices yet, to ask for a partial invoice's percentage
	const openQuote = await api('POST', '/api/documents', {
		kind: 'quote',
		customer_id: krume.id,
		title: 'Wartungsvertrag',
		lines: [{ description: 'Wartung', quantity: '12', unit: 'month', unit_price: 9000 }]
	});
	await api('POST', `/api/documents/${openQuote.id}/issue`);
	await api('POST', `/api/documents/${openQuote.id}/outcome`, { outcome: 'accepted' });
	const invoice = await api('POST', '/api/documents', {
		kind: 'invoice',
		customer_id: krume.id,
		discount_percent: '5',
		lines: [{ description: 'Wartung im Oktober', quantity: '2.5', unit: 'hour', unit_price: 8500, discount_amount: 2500 }]
	});
	const paidDay = new Date(Date.now() - 30 * 86400000).toISOString().slice(0, 10);
	const paidStart = Date.parse(`${paidDay}T09:00:00Z`) / 1000;
	await api('POST', '/api/time', { project_id: relaunch.id, todo_id: todos[3].id, started_at: paidStart, ended_at: paidStart + 7200 });
	const paidTime = await api('POST', '/api/documents', { kind: 'invoice', customer_id: krume.id, project_id: relaunch.id });
	await api('POST', `/api/documents/${paidTime.id}/time`, { from: paidDay, to: paidDay, group: 'todo' });
	const issuedTime = await api('POST', `/api/documents/${paidTime.id}/issue`);
	await api('POST', `/api/documents/${paidTime.id}/payments`, { date: issuedTime.issue_date, amount: issuedTime.amount_due.minor });
	await api('POST', `/api/documents/${invoice.id}/time`, { group: 'todo', rounding: 15 });
	await api('POST', '/api/time', { project_id: relaunch.id, todo_id: todos[5].id, started_at: earlier - 9000, ended_at: earlier - 6300 });
	const issuedInvoice = await api('POST', '/api/documents', {
		kind: 'invoice',
		customer_id: krume.id,
		timesheet: true,
		discount_amount: 4000,
		lines: [{ description: 'Lizenz Kassensystem', quantity: '1', unit: 'piece', unit_price: 49000, discount_percent: '10' }]
	});
	await api('POST', `/api/documents/${issuedInvoice.id}/issue`);
	await api('POST', `/api/documents/${issuedInvoice.id}/payments`, { date: '2026-11-01', amount: 20000 });
	await api('POST', '/api/snippets', { name: 'Zahlungshinweis', language: 'de', body: 'Bitte überweisen Sie den Betrag ohne Abzug.' });

	await screen('books-start', `${origin}/books`);
	await api('POST', '/api/books', { chart: 'skr03', start_date: '2025-01-01' });
	const accounts = await api('GET', '/api/accounts');
	const account = (number) => accounts.find((a) => a.number === number).id;
	await api('POST', '/api/postings', {
		date: '2026-01-01',
		description: 'Eröffnungsbilanz',
		lines: [
			{ account_id: account('1200'), amount: 1250000 },
			{ account_id: account('1000'), amount: 35000 },
			{ account_id: account('0800'), amount: -1285000 }
		]
	});
	const deposit = await api('POST', '/api/postings', {
		date: '2026-02-03',
		description: 'Privateinlage',
		lines: [
			{ account_id: account('1200'), amount: 50000 },
			{ account_id: account('1890'), amount: -50000 }
		]
	});
	await api('POST', `/api/postings/${deposit.id}/reverse`, { date: '2026-02-04' });

	// receipts: an XRechnung booked and paid, and a photo of a bill still a draft
	const uploadReceipt = (name, type, content) =>
		evaluate(`(async () => {
			const { csrf_token } = await (await fetch('/api/session')).json();
			const form = new FormData();
			const content = ${JSON.stringify(content)};
			const blob = content === null
				? await new Promise((done) => {
						const canvas = document.createElement('canvas');
						canvas.width = 420;
						canvas.height = 560;
						const c = canvas.getContext('2d');
						c.fillStyle = '#fbf8f1';
						c.fillRect(0, 0, 420, 560);
						c.fillStyle = '#222';
						c.font = 'bold 26px serif';
						c.fillText('Gasthaus Linde', 40, 70);
						c.font = '18px monospace';
						['Mittagstisch       2x 18,50', 'Apfelschorle       2x  3,40', '', 'Netto                  40,00', 'MwSt 19 %               7,60', 'Summe                  47,60 EUR']
							.forEach((line, i) => c.fillText(line, 40, 140 + i * 32));
						canvas.toBlob(done, 'image/png');
					})
				: new Blob([content], { type: ${JSON.stringify(type)} });
			form.append('file', blob, ${JSON.stringify(name)});
			const response = await fetch('/api/receipts', { method: 'POST', body: form, headers: { 'x-csrf-token': csrf_token } });
			return response.json();
		})()`);
	const ubl = `<?xml version="1.0" encoding="UTF-8"?>
<Invoice xmlns="urn:oasis:names:specification:ubl:schema:xsd:Invoice-2" xmlns:cac="urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2" xmlns:cbc="urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2">
<cbc:ID>HA-2026-0815</cbc:ID><cbc:IssueDate>2026-03-02</cbc:IssueDate><cbc:DueDate>2026-03-16</cbc:DueDate><cbc:DocumentCurrencyCode>EUR</cbc:DocumentCurrencyCode>
<cac:AccountingSupplierParty><cac:Party><cac:PartyName><cbc:Name>Hosting &amp; Mehr AG</cbc:Name></cac:PartyName>
<cac:PostalAddress><cbc:StreetName>Serverweg 4</cbc:StreetName><cbc:CityName>Nürnberg</cbc:CityName><cbc:PostalZone>90402</cbc:PostalZone><cac:Country><cbc:IdentificationCode>DE</cbc:IdentificationCode></cac:Country></cac:PostalAddress>
<cac:PartyTaxScheme><cbc:CompanyID>DE811907980</cbc:CompanyID><cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme></cac:PartyTaxScheme></cac:Party></cac:AccountingSupplierParty>
<cac:TaxTotal><cbc:TaxAmount currencyID="EUR">19.00</cbc:TaxAmount><cac:TaxSubtotal><cbc:TaxableAmount currencyID="EUR">100.00</cbc:TaxableAmount><cbc:TaxAmount currencyID="EUR">19.00</cbc:TaxAmount><cac:TaxCategory><cbc:Percent>19</cbc:Percent></cac:TaxCategory></cac:TaxSubtotal></cac:TaxTotal>
<cac:InvoiceLine><cbc:ID>1</cbc:ID><cac:Item><cbc:Name>Managed Server März</cbc:Name><cac:ClassifiedTaxCategory><cbc:Percent>19</cbc:Percent></cac:ClassifiedTaxCategory></cac:Item></cac:InvoiceLine>
</Invoice>`;
	const hosting = await uploadReceipt('xrechnung.xml', 'application/xml', ubl);
	await api('POST', `/api/receipts/${hosting.id}/book`, { paid_from: null });
	await api('POST', `/api/receipts/${hosting.id}/payments`, { date: '2026-03-10', amount: 11900 });
	const photo = await uploadReceipt('bon.png', 'image/png', null);
	// a chair booked on a fixed-asset account without registering it as an asset
	const chair = await uploadReceipt('stuhl.png', 'image/png', null);
	const restaurant = await api('POST', '/api/suppliers', { name: 'Gasthaus Linde', city: 'Dresden' });
	// a bank account with a statement: one transaction matched, three to match
	const girokonto = await api('POST', '/api/bank-accounts', {
		name: 'Girokonto',
		iban: 'DE89370400440532013000',
		ledger_account_id: account('1200')
	});
	const invoiceNumber = (await api('GET', `/api/documents/${issuedInvoice.id}`)).number;
	const entry = (date, amount, direction, party, iban, purpose) => `<Ntry><Amt Ccy="EUR">${amount}</Amt>
		<CdtDbtInd>${direction}</CdtDbtInd><Sts><Cd>BOOK</Cd></Sts><BookgDt><Dt>${date}</Dt></BookgDt><ValDt><Dt>${date}</Dt></ValDt>
		<NtryDtls><TxDtls><RltdPties>${party ? `<${direction === 'CRDT' ? 'Dbtr' : 'Cdtr'}><Nm>${party}</Nm></${direction === 'CRDT' ? 'Dbtr' : 'Cdtr'}>` : ''}
		${iban ? `<${direction === 'CRDT' ? 'DbtrAcct' : 'CdtrAcct'}><Id><IBAN>${iban}</IBAN></Id></${direction === 'CRDT' ? 'DbtrAcct' : 'CdtrAcct'}>` : ''}</RltdPties>
		<RmtInf><Ustrd>${purpose}</Ustrd></RmtInf></TxDtls></NtryDtls></Ntry>`;
	const camt = `<?xml version="1.0" encoding="UTF-8"?><Document xmlns="urn:iso:std:iso:20022:tech:xsd:camt.053.001.08"><BkToCstmrStmt><Stmt>
		<Acct><Id><IBAN>DE89370400440532013000</IBAN></Id></Acct>
		${entry('2026-11-02', '383.10', 'CRDT', 'Baeckerei Krume GmbH', 'DE44500105175407324931', `Rechnung ${invoiceNumber} Restbetrag`)}
		${entry('2026-11-03', '4.90', 'DBIT', '', '', 'Kontofuehrungsentgelt Oktober')}
		${entry('2026-11-05', '250.00', 'DBIT', 'Erika Muster', 'DE02120300000000202051', 'Privatentnahme')}
		${entry('2026-03-11', '119.00', 'DBIT', 'Hosting und Mehr AG', 'DE02120300000000202051', 'HA-2026-0815 Kundennummer 4711')}
		</Stmt></BkToCstmrStmt></Document>`;
	await evaluate(`(async () => {
		const { csrf_token } = await (await fetch('/api/session')).json();
		const form = new FormData();
		form.append('file', new Blob([${JSON.stringify(camt)}], { type: 'application/xml' }), 'camt053.xml');
		await fetch('/api/bank-accounts/${girokonto.id}/import', { method: 'POST', body: form, headers: { 'x-csrf-token': csrf_token } });
	})()`);
	const fee = (await api('GET', `/api/bank-transactions?bank_account_id=${girokonto.id}`)).find((t) => t.amount === -490);
	await api('POST', `/api/bank-transactions/${fee.id}/match`, { parts: [{ kind: 'account', id: account('4970'), amount: -490 }] });

	const dunning = await api('POST', `/api/documents/${issuedInvoice.id}/follow-up`, { kind: 'dunning' });
	await api('POST', `/api/documents/${dunning.id}/issue`);

	await api('PUT', `/api/receipts/${photo.id}`, {
		supplier_id: restaurant.id,
		date: '2026-04-03',
		lines: [{ description: 'Geschäftsessen mit Kundin', account_id: account('4650'), net: 4000, vat_rate: '19' }]
	});
	await api('PUT', `/api/receipts/${chair.id}`, {
		supplier_id: restaurant.id,
		date: '2026-05-06',
		lines: [{ description: 'Bürostuhl', account_id: account('0420'), net: 45000, vat_rate: '19' }]
	});
	await api('POST', `/api/receipts/${chair.id}/book`, { paid_from: null });


	// fixed assets bought before the books started: a laptop over three years and a low-value monitor
	await api('POST', '/api/postings', {
		date: '2025-01-01',
		description: 'Laptop und Monitor',
		lines: [
			{ account_id: account('0420'), amount: 180000 },
			{ account_id: account('0480'), amount: 30000 },
			{ account_id: account('1200'), amount: -210000 }
		]
	});
	const thinkpad = await api('POST', '/api/assets', {
		name: 'Laptop ThinkPad X1',
		kind: 'office',
		method: 'straight_line',
		life_months: 36,
		account_id: account('0420'),
		acquired: '2024-11-15',
		cost: 180000
	});
	const laptopPrivate = await api('POST', '/api/private-items', {
		name: 'Laptop privat',
		acquired: '2026-03-17',
		cost: 144000,
		life_years: 3,
		shares: [
			{ month: '2026-08', percent: 30 },
			{ month: '2027-04', percent: 45 }
		]
	});
	await api('POST', '/api/assets', {
		name: 'Monitor 27"',
		kind: 'office',
		method: 'low_value',
		account_id: account('0480'),
		acquired: '2024-11-15',
		cost: 30000
	});
	// attachments: a private item's invoice and memo, an asset's terms in a corrected version, a receipt's offer
	const attach = (path, name, label) =>
		evaluate(`(async () => {
			const { csrf_token } = await (await fetch('/api/session')).json();
			const form = new FormData();
			form.append('file', new Blob(['%PDF-1.4 ${name}'], { type: 'application/pdf' }), '${name}');
			if (${JSON.stringify(label)} !== null) form.append('label', ${JSON.stringify(label)});
			return (await fetch('${path}', { method: 'POST', body: form, headers: { 'x-csrf-token': csrf_token } })).json();
		})()`);
	await attach(`/api/private-items/${laptopPrivate.id}/attachments`, 'rechnung.pdf', 'Rechnung');
	await attach(`/api/private-items/${laptopPrivate.id}/attachments`, 'aktennotiz.pdf', 'Aktennotiz zur Aufteilung der Nutzung');
	const terms = await attach(`/api/assets/${thinkpad.id}/attachments`, 'garantie.pdf', 'Garantiebedingungen des Herstellers');
	await attach(`/api/attachments/${terms[0].id}/replace`, 'garantie-2.pdf', null);
	await attach(`/api/receipts/${hosting.id}/attachments`, 'leistung.pdf', 'Leistungsbeschreibung');
	await api('POST', `/api/documents/${quote.id}/outcome`, { outcome: 'accepted' });
	const partial = await api('POST', `/api/documents/${quote.id}/follow-up`, { kind: 'invoice', invoice_type: 'partial', percent: '30' });
	const issuedPartial = await api('POST', `/api/documents/${partial.id}/issue`);
	await api('POST', `/api/documents/${partial.id}/payments`, { date: issuedPartial.issue_date, amount: issuedPartial.amount_due.minor });
	const unpaid = await api('POST', `/api/documents/${quote.id}/follow-up`, { kind: 'invoice', invoice_type: 'partial', percent: '20' });
	await api('POST', `/api/documents/${unpaid.id}/issue`);
	const finalDraft = await api('POST', `/api/documents/${quote.id}/follow-up`, { kind: 'invoice', invoice_type: 'final' });
	await api('POST', '/api/recurring-invoices', {
		customer_id: krume.id,
		title: 'Wartung und Hosting',
		interval: 'monthly',
		period: 'arrears',
		next_date: '2026-09-30',
		discount_percent: '5',
		lines: [{ description: 'Wartungspauschale', quantity: '1', unit: 'month', unit_price: 12000, discount_amount: 2000 }]
	});
	await screen('document-final-draft', `${origin}/documents/${finalDraft.id}`);
	await api('POST', `/api/documents/${finalDraft.id}/issue`);
	await screen('overview', `${origin}/`);
	await screen('help', `${origin}/help`);
	await screen('account', `${origin}/account`);
	await screen('hint-dialog', `${origin}/business`, () => click('.hint'));
	await screen('recurring', `${origin}/recurring`);
	await screen('recurring-edit', `${origin}/recurring`, () => click('.card-list .row'));
	await screen('recurring-edit-end', `${origin}/recurring`, async () => {
		await click('.card-list .row');
		await settle();
		await evaluate("document.querySelector('dialog .buttons').scrollIntoView()");
	});
	await screen('document-final', `${origin}/documents/${finalDraft.id}`);
	await screen('customers', `${origin}/customers`);
	await screen('customer', `${origin}/customers/${krume.id}`);
	await screen('projects', `${origin}/projects`);
	await screen('project', `${origin}/projects/${relaunch.id}`);
	await screen('customer-edit', `${origin}/customers/${krume.id}`, () => click('.page-head .row button'));
	await screen('activities', `${origin}/activities`);
	await screen('statuses', `${origin}/statuses`);
	await screen('layouts', `${origin}/layouts`);
	await screen('layouts-upload', `${origin}/layouts`, () => click('.page-head button.primary'));
	await screen('snippets', `${origin}/snippets`);
	await screen('documents', `${origin}/documents`);
	await screen('document-draft', `${origin}/documents/${invoice.id}`);
	await screen('document-quote', `${origin}/documents/${quote.id}`);
	await screen('document-invoice', `${origin}/documents/${issuedInvoice.id}`);
	await screen('books', `${origin}/books`);
	await screen('books-accounts', `${origin}/books`, async () => {
		await click('[role=radiogroup] [role=radio]:nth-child(2)');
		await settle();
	});
	await screen('books-posting', `${origin}/books`, () => click('.page-head button.primary'));
	await screen('receipts', `${origin}/receipts`);
	await screen('receipt-draft', `${origin}/receipts/${photo.id}`);
	await screen('receipt-booked', `${origin}/receipts/${hosting.id}`);
	await screen('receipt-needs-asset', `${origin}/receipts/${chair.id}`);
	await screen('confirm-dialog', `${origin}/receipts/${photo.id}`, async () => {
		await until('the receipt', () => evaluate("!!document.querySelector('.page-head .row button.ghost')"));
		await click('.page-head .row button.ghost');
		await until('the dialog', () => evaluate("[...document.querySelectorAll('dialog')].some((d) => d.open)"));
	});
	await screen('prompt-dialog', `${origin}/documents/${openQuote.id}`, async () => {
		const partial = "[...document.querySelectorAll('button')].find((b) => /Abschlagsrechnung|Partial invoice/.test(b.textContent))";
		await until('the quote', () => evaluate(`!!${partial}`));
		await evaluate(`${partial}.click()`);
		await until('the dialog', () => evaluate("!!document.querySelector('dialog[open] input')"));
	});
	await screen('suppliers', `${origin}/suppliers`);
	await screen('open-items', `${origin}/open-items`);
	await screen('document-dunning', `${origin}/documents/${dunning.id}`);
	await screen('bank', `${origin}/bank`);
	await screen('bank-match', `${origin}/bank`, async () => {
		await until('the transactions', () => evaluate("!!document.querySelector('.transactions button')"));
		await click('.transactions li:nth-child(2) button');
		await until('the match dialog', () => evaluate("!!document.querySelector('dialog[open] .summary-box')"));
	});
	await screen('bank-all', `${origin}/bank`, async () => {
		await click('[role=radiogroup] [role=radio]:nth-child(2)');
		await settle();
	});
	const choose = (selector, value) =>
		evaluate(`(() => {
			const el = document.querySelector(${JSON.stringify(selector)});
			el.value = ${JSON.stringify(value)};
			el.dispatchEvent(new Event('change', { bubbles: true }));
		})()`);
	await screen('tax-vat', `${origin}/tax`, async () => {
		await until('the books', () => evaluate("!!document.querySelector('select.narrow')"));
		await choose('select.narrow', 'y');
		await until('the figures', () => evaluate("!!document.querySelector('details')"));
		await click('details summary');
	});
	await screen('tax-euer', `${origin}/tax`, async () => {
		await until('the books', () => evaluate("!!document.querySelector('[role=radiogroup]')"));
		await click('[role=radiogroup] [role=radio]:nth-child(2)');
		await until('the EÜR', () => evaluate("!!document.querySelector('.totals')"));
	});
	await screen('tax-euer-elster', `${origin}/tax`, async () => {
		await until('the books', () => evaluate("!!document.querySelector('[role=radiogroup]')"));
		await click('[role=radiogroup] [role=radio]:nth-child(2)');
		await until('the EÜR', () => evaluate("!!document.querySelector('.totals')"));
		await evaluate("document.querySelector('[role=radiogroup][aria-label=Ansicht], [role=radiogroup][aria-label=View]').querySelector('[role=radio]:nth-child(2)').click()");
		await until('the entries', () => evaluate("!!document.querySelector('.elster-row')"));
	});
	await screen('tax-exports', `${origin}/tax`, async () => {
		await until('the books', () => evaluate("!!document.querySelector('[role=radiogroup]')"));
		await click('[role=radiogroup] [role=radio]:nth-child(3)');
		await until('the export', () => evaluate("!!document.querySelector('a[download]')"));
	});
	await screen('tax-deadlines', `${origin}/tax`, async () => {
		await until('the books', () => evaluate("!!document.querySelector('[role=radiogroup]')"));
		await click('[role=radiogroup] [role=radio]:nth-child(4)');
		await until('the calendar', () => evaluate("!!document.querySelector('.deadlines') && !!document.querySelector('section .row button')"));
		await click('section .row button.primary');
		// renewing an existing link asks first
		await settle();
		await evaluate("document.querySelector('dialog[open] button.danger')?.click()");
		await until('the link', () => evaluate("!!document.querySelector('.link input')"));
	});
	await screen('assets', `${origin}/assets`);
	await screen('assets-register', `${origin}/assets`, async () => {
		await until('the assets', () => evaluate("!!document.querySelector('[role=radiogroup]')"));
		await click('[role=radiogroup] [role=radio]:nth-child(3)');
		await choose('select.year', '2026');
		await until('the register', () => evaluate("!!document.querySelector('.table-wrap')"));
	});
	await screen('assets-new', `${origin}/assets`, () => click('.page-head button.primary'));
	await screen('assets-private', `${origin}/assets?private`, () =>
		until('the private items', () => evaluate("!!document.querySelector('.assets .schedule')"))
	);
	await screen('assets-private-edit', `${origin}/assets?private`, async () => {
		await until('the private items', () => evaluate("!!document.querySelector('.assets .head button')"));
		await click('.assets .head button');
	});
	await screen('assets-contribute', `${origin}/assets?private`, async () => {
		await until('the private items', () => evaluate("!!document.querySelector('.assets .head button')"));
		await click('.assets .head button:nth-child(2)');
	});
	await screen('assets-private-attach', `${origin}/assets?private`, async () => {
		await until('the private items', () => evaluate("!!document.querySelector('.attached .stack > div > button')"));
		await click('.attached .stack > div > button');
	});
	await screen('assets-earlier', `${origin}/assets`, async () => {
		await until('the assets', () => evaluate("!!document.querySelector('.attached [aria-expanded]')"));
		await click('.attached [aria-expanded]');
	});
	await screen('todos-board', `${origin}/todos`, () => evaluate("localStorage.setItem('todos.view', 'board')"));
	await screen('todos-list', `${origin}/todos`, async () => {
		await click('[role=radiogroup] [role=radio]');
		await settle();
	});
	await screen('todo', `${origin}/todos/${todos[3].id}`);
	await screen('time', `${origin}/time`);
	await screen('time-entry', `${origin}/time`, () => click('.actions button:not(.primary)'));
	await screen('timers', `${origin}/time`, () => click('.timer-bar'), ['phone']);

	// drags a card for real: with the mouse on a desktop board, by long press and holding it at
	// the edge on a phone, then checks where the server put it
	const center = (selector) =>
		evaluate(`(() => {
			const r = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect();
			return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
		})()`);
	const statusOf = async (todo) => (await api('GET', `/api/todos/${todo.id}`)).todo.status_id;

	await view('desktop', 'light');
	await open(`${origin}/todos`);
	await click('[role=radiogroup] [role=radio]:nth-child(2)');
	await settle();
	let from = await center(`[data-todo="${todos[0].id}"]`);
	let to = await center('[data-status="3"] h2');
	const mouse = (type, { x, y }) =>
		cdp.send('Input.dispatchMouseEvent', { type, x, y, button: 'left', buttons: type === 'mouseReleased' ? 0 : 1, clickCount: 1 });
	await mouse('mousePressed', from);
	for (let i = 1; i <= 10; i++) {
		await mouse('mouseMoved', { x: from.x + ((to.x - from.x) * i) / 10, y: from.y + ((to.y + 40 - from.y) * i) / 10 });
		await sleep(30);
	}
	await mouse('mouseReleased', { x: to.x, y: to.y + 40 });
	await settle();
	if ((await statusOf(todos[0])) !== 3) failures.push('desktop board: dragging a card to "Wartet" did not move it');

	await view('phone', 'light');
	await open(`${origin}/todos`);
	from = await center(`[data-todo="${todos[1].id}"]`);
	const touch = (type, points) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: points });
	await touch('touchStart', [from]);
	await sleep(500);
	const edge = { x: widths.phone.width - 10, y: from.y };
	for (let i = 1; i <= 8; i++) {
		await touch('touchMove', [{ x: from.x + ((edge.x - from.x) * i) / 8, y: from.y }]);
		await sleep(30);
	}
	await shoot('board-drag', 'phone', 'light');
	await sleep(800);
	await touch('touchMove', [{ x: widths.phone.width / 2, y: from.y + 20 }]);
	await sleep(100);
	await touch('touchEnd', []);
	await settle();
	if ((await statusOf(todos[1])) !== 2) failures.push('phone board: holding a card at the right edge did not move it to "In Arbeit"');
	await screen('business', `${origin}/business`);
	const { values: kept } = await api('GET', '/api/business');
	await api('PUT', '/api/business', { ...kept, simple_books: true });
	await screen('simple-overview', `${origin}/`);
	await screen('simple-income', `${origin}/income`, async () => {
		await click('[role=radiogroup] [role=radio]:nth-child(2)');
		await settle();
	});
	await screen('simple-income-receive', `${origin}/income`, async () => {
		await until('the invoices', () => evaluate("!!document.querySelector('td.actions button')"));
		await click('td.actions button');
		await until('the payment dialog', () => evaluate("!!document.querySelector('dialog[open] form')"));
	});
	await screen('simple-expenses', `${origin}/receipts`);
	await screen('simple-receipt-draft', `${origin}/receipts/${photo.id}`);
	await screen('simple-receipt-booked', `${origin}/receipts/${hosting.id}`);
	await screen('simple-bank-match', `${origin}/bank`, async () => {
		await until('the transactions', () => evaluate("!!document.querySelector('.transactions button')"));
		await click('.transactions li:nth-child(2) button');
		await until('the match dialog', () => evaluate("!!document.querySelector('dialog[open] .summary-box')"));
		await click('dialog[open] form > .row button.ghost');
		await settle();
	});
	await screen('simple-suppliers', `${origin}/suppliers`);
	await screen('simple-business', `${origin}/business`);

	// #131 step 13: a Kleinunternehmer paying through the private account
	await api('PUT', '/api/business', { ...kept, taxation: 'small_business', simple_books: null });
	await api('PUT', `/api/bank-accounts/${girokonto.id}`, { name: girokonto.name, archived: true });
	const year = new Date().getFullYear();
	const euerOf = () => api('GET', `/api/tax/euer?year=${year}`);
	const before = await euerOf();
	await open(`${origin}/`);
	const nav = await evaluate("[...document.querySelectorAll('nav.sidebar a.item')].map((a) => a.getAttribute('href'))");
	for (const href of ['/income', '/receipts']) if (!nav.includes(href)) failures.push(`private account: ${href} missing from the sidebar`);
	for (const href of ['/bank', '/books', '/open-items']) if (nav.includes(href)) failures.push(`private account: ${href} still in the sidebar`);

	const ticket = await uploadReceipt('bon.png', 'image/png', null);
	await api('PUT', `/api/receipts/${ticket.id}`, {
		supplier_id: restaurant.id,
		date: `${year}-01-02`,
		lines: [{ description: 'Druckerpapier', account_id: account('4930'), net: 2380, vat_rate: '0' }]
	});
	await open(`${origin}/receipts/${ticket.id}`);
	await until('the paid-through choice', () => evaluate("!!document.querySelector('form.card select option:checked')"));
	const paidThrough = await evaluate("[...document.querySelectorAll('form.card select')].at(-1).selectedOptions[0].textContent");
	if (paidThrough !== 'Private account') failures.push(`private account: a receipt starts as paid through "${paidThrough}"`);
	const paidOn = new Date().toISOString().slice(0, 10);
	await evaluate(`(() => {
		const el = [...document.querySelectorAll('form.card input[type=date]')].at(-1);
		el.value = ${JSON.stringify(paidOn)};
		el.dispatchEvent(new Event('input', { bubbles: true }));
	})()`);
	await evaluate("[...document.querySelectorAll('form.card .actions button')].at(-1).click()");
	await until('the confirmation', () => evaluate("!!document.querySelector('dialog[open] form .row button.primary')"));
	await click('dialog[open] form .row button.primary');
	await until('the receipt to be booked', async () => (await api('GET', `/api/receipts/${ticket.id}`)).status === 'booked');
	const booked = await api('GET', `/api/receipts/${ticket.id}`);
	if (booked.amount_due !== 0 || booked.payments[0]?.account_id !== account('1890') || booked.payments[0]?.date !== paidOn)
		failures.push(`private account: receipt paid ${JSON.stringify(booked.payments)}, due ${booked.amount_due}`);

	const dueBefore = await api('GET', '/api/documents?kind=invoice&status=issued');
	await open(`${origin}/income`);
	await until('an open invoice', () => evaluate("!!document.querySelector('td.actions button')"));
	await click('td.actions button');
	await until('the payment dialog', () => evaluate("!!document.querySelector('dialog[open] form select')"));
	const receivedOn = await evaluate("document.querySelector('dialog[open] form select').selectedOptions[0].textContent");
	if (receivedOn !== 'Private account') failures.push(`private account: a payment starts as received on "${receivedOn}"`);
	await click('dialog[open] form button.primary');
	await until('the payment', async () =>
		(await api('GET', '/api/documents?kind=invoice&status=issued')).some((d) => d.amount_due === 0 && dueBefore.find((b) => b.id === d.id)?.amount_due > 0)
	);
	const settled = (await api('GET', '/api/documents?kind=invoice&status=issued')).find(
		(d) => d.amount_due === 0 && dueBefore.find((b) => b.id === d.id)?.amount_due > 0
	);
	const received = dueBefore.find((d) => d.id === settled.id).amount_due;
	const payment = (await api('GET', `/api/documents/${settled.id}`)).payments.at(-1);
	if (payment.account_id !== account('1800')) failures.push(`private account: invoice paid onto account ${payment.account_id}`);

	const after = await euerOf();
	if (after.deposits - before.deposits !== 2380) failures.push(`private account: Einlagen grew by ${after.deposits - before.deposits}, not 2380`);
	if (after.withdrawals - before.withdrawals !== received) failures.push(`private account: Entnahmen grew by ${after.withdrawals - before.withdrawals}, not ${received}`);
	if (after.expenses - before.expenses !== 2380) failures.push(`private account: expenses grew by ${after.expenses - before.expenses}, not 2380`);
	if (after.income <= before.income) failures.push('private account: the payment added no income');
	await screen('private-overview', `${origin}/`);
	await screen('private-expenses', `${origin}/receipts`);
	await screen('private-receipt-booked', `${origin}/receipts/${ticket.id}`);
	await screen('private-income', `${origin}/income`);
	await api('PUT', `/api/bank-accounts/${girokonto.id}`, { name: girokonto.name, archived: false });
	await api('PUT', '/api/business', kept);
	await screen('audit', `${origin}/audit`);
	await api('POST', '/api/tokens', { name: 'Zeitimport', scopes: ['work:read', 'work:write'] });
	await screen('account', `${origin}/account`);
	await screen('backup', `${origin}/backup`);
	await screen('process-documentation', `${origin}/process-documentation`);
	await api('POST', '/api/years/2025/close');
	await screen('retention', `${origin}/retention`);
	await screen('more', `${origin}/`, () => click('.bar button'), ['phone']);

	let invitation;
	await screen('users', `${origin}/users`, async () => {
		await fill([['form.invite input', 'Lena Meyer']]);
		await click('form.invite button.primary');
		invitation = await until('the invitation link', () => evaluate("document.querySelector('dialog[open] code')?.textContent"));
	});
	await screen('users-list', `${origin}/users`);

	await cdp.send('Network.clearBrowserCookies');
	await screen('sign-in', `${origin}/sign-in`);
	await screen('invitation', invitation);

	cdp.close();
	console.log(`screenshots in ${out}`);
} catch (error) {
	failures.push(String(error.stack ?? error));
} finally {
	children.forEach((child) => child.kill());
}

if (failures.length) {
	console.error(failures.join('\n'));
	process.exit(1);
}
