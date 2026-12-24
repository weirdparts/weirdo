// @ts-check
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { basename } from 'node:path';
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';
import starlightLinksValidator from 'starlight-links-validator';

const site = 'https://docs.weirdware.net';

// Bundle the body, italic wordmark and code fonts in the shared stylesheet
// so the first paint doesn't wait on a second round of font requests.
const initialFonts = new Set([
	'rubik-latin-wght-normal.woff2',
	'rubik-latin-wght-italic.woff2',
	'sometype-mono-latin-400-normal.woff2',
]);

// Fail the build if the datasheet manifest points at files that are missing
// or do not match their recorded size and hash.
function checkDatasheets() {
	return {
		name: 'weird-datasheets',
		hooks: {
			/** @param {{ command: string }} options */
			'astro:config:setup': ({ command }) => {
				if (command !== 'build') return;
				const root = new URL('./', import.meta.url);
				const entries = JSON.parse(readFileSync(new URL('src/data/datasheets.json', root), 'utf8'));
				if (!Array.isArray(entries)) throw new Error('src/data/datasheets.json must be an array');
				const ids = new Set(entries.map((e) => e.id));
				const problems = [];
				const mirrors = new Set();
				if (ids.size !== entries.length) problems.push('duplicate ids');
				for (const e of entries) {
					const where = `datasheet "${e.id}"`;
					for (const key of ['id', 'title', 'vendor', 'kind', 'language', 'source_url', 'retrieved']) {
						if (typeof e[key] !== 'string' || !e[key]) problems.push(`${where}: missing ${key}`);
					}
					if (!Array.isArray(e.parts) || e.parts.length === 0) problems.push(`${where}: parts must be a non-empty array`);
					if (e.translation_of && !ids.has(e.translation_of)) problems.push(`${where}: unknown translation_of "${e.translation_of}"`);
					if (e.external === true) {
						if (!URL.canParse(e.source_url) || new URL(e.source_url).protocol !== 'https:') problems.push(`${where}: external source requires HTTPS`);
						if ('file' in e || 'bytes' in e || 'sha256' in e) problems.push(`${where}: external document must not be mirrored`);
						continue;
					}
					if (typeof e.file !== 'string' || !e.file.startsWith('/datasheets/')) {
						problems.push(`${where}: file must start with /datasheets/`);
						continue;
					}
					mirrors.add(e.file);
					const path = new URL(`public${e.file}`, root);
					if (!existsSync(path)) {
						problems.push(`${where}: public${e.file} does not exist`);
						continue;
					}
					const data = readFileSync(path);
					if (data.length !== e.bytes) problems.push(`${where}: size is ${data.length}, manifest says ${e.bytes}`);
					const sha = createHash('sha256').update(data).digest('hex');
					if (sha !== e.sha256) problems.push(`${where}: sha256 mismatch`);
				}
				for (const name of readdirSync(new URL('public/datasheets/', root), { recursive: true })) {
					if (/\.pdf$/i.test(name) && !mirrors.has('/datasheets/' + name.replaceAll('\\', '/'))) {
						problems.push(`unlisted PDF in public/datasheets/${name}`);
					}
				}
				if (problems.length) throw new Error(`Datasheet manifest problems:\n  ${problems.join('\n  ')}`);
			},
		},
	};
}

export default defineConfig({
	site,
	trailingSlash: 'always',
	vite: {
		// docs/internal holds development records and build outputs, not site content.
		server: { watch: { ignored: ['**/internal/**'] } },
		build: {
			assetsInlineLimit(file) {
				if (initialFonts.has(basename(file))) return true;
			},
		},
	},
	integrations: [
		checkDatasheets(),
		starlight({
			title: 'weirdware docs',
			pagination: false,
			description: 'Weirdo and weird-hal guides for Chiare, Diretta, Aria and custom board configurations.',
			favicon: '/favicon.svg',
			editLink: { baseUrl: 'https://github.com/weirdparts/weirdo/edit/main/docs/' },
			customCss: [
				'@fontsource-variable/rubik/wght.css',
				'@fontsource-variable/rubik/wght-italic.css',
				'@fontsource/sometype-mono/400.css',
				'./src/styles/weird.css',
			],
			components: {
				SiteTitle: './src/components/SiteTitle.astro',
				SocialIcons: './src/components/SocialIcons.astro',
				Footer: './src/components/Footer.astro',
				EditLink: './src/components/EditLink.astro',
			},
			head: [
				{ tag: 'meta', attrs: { property: 'og:image', content: `${site}/og.png` } },
				{ tag: 'meta', attrs: { property: 'og:image:width', content: '1200' } },
				{ tag: 'meta', attrs: { property: 'og:image:height', content: '630' } },
				{ tag: 'meta', attrs: { name: 'twitter:card', content: 'summary_large_image' } },
				{ tag: 'meta', attrs: { name: 'theme-color', content: '#ffffff', media: '(prefers-color-scheme: light)' } },
				{ tag: 'meta', attrs: { name: 'theme-color', content: '#111111', media: '(prefers-color-scheme: dark)' } },
			],
			expressiveCode: {
				themes: ['github-dark-default'],
				useStarlightDarkModeSwitch: false,
				useStarlightUiThemeColors: false,
				styleOverrides: {
					borderRadius: '0',
					borderColor: 'transparent',
					borderWidth: '0',
					codeBackground: 'var(--weird-term-bg)',
					codeForeground: 'var(--weird-term-ink)',
					codeFontFamily: '"Sometype Mono", ui-monospace, SFMono-Regular, Menlo, monospace',
					codeFontSize: '0.8125rem',
					codeLineHeight: '1.6',
					codePaddingBlock: '1rem',
					codePaddingInline: '1.125rem',
					uiFontFamily: 'var(--__sl-font)',
					frames: {
						shadowColor: 'transparent',
						frameBoxShadowCssValue: 'none',
						editorBackground: 'var(--weird-term-bg)',
						editorTabBarBackground: 'var(--weird-term-bg)',
						editorActiveTabBackground: 'var(--weird-term-bg)',
						editorActiveTabIndicatorTopColor: 'transparent',
						editorActiveTabIndicatorBottomColor: 'var(--weird-term-ink)',
						editorTabBarBorderBottomColor: 'transparent',
						terminalBackground: 'var(--weird-term-bg)',
						terminalTitlebarBackground: 'var(--weird-term-bg)',
						terminalTitlebarBorderBottomColor: 'transparent',
						terminalTitlebarDotsOpacity: '0',
						inlineButtonBackground: 'var(--weird-term-ink)',
						inlineButtonForeground: 'var(--weird-term-ink)',
						inlineButtonBorder: 'var(--weird-term-ink)',
					},
				},
			},
			sidebar: [
				{ label: 'Start here', items: [
					{ label: 'Choose your board', slug: '' },
					'start/install',
				] },
				{ label: 'Boards', items: [
					'boards/chiare', 'boards/diretta', 'boards/aria', 'boards/custom-boards',
				] },
				{ label: 'Programming your board', items: [
					'programming', 'programming/arduino', 'programming/micropython',
					'programming/rust', 'programming/embassy', 'programming/fpga',
				] },
				{ label: 'Using Weirdo', items: [
					{ label: 'Find your way around', slug: 'ide' },
					'ide/projects', 'ide/build', 'ide/debug', 'ide/shortcuts', 'ide/assistant',
					'help/troubleshooting',
				] },
				{ label: 'Projects', items: [
					'programming/switch', 'programming/beacon', 'programming/light-meter', 'examples',
				] },
				{ label: 'Reference', items: [
					'reference/commands', 'reference/pinouts', 'reference/datasheets',
				] },
				{ label: 'Rust HAL', collapsed: true, items: [
					{ label: 'Choose a chip', slug: 'hal' },
					'hal/chiare', 'hal/diretta', 'hal/d121',
					{ label: 'Project setup', collapsed: true, items: [
						'rust', 'hal/board-files', 'hal/api',
					] },
					{ label: 'CH32X035', collapsed: true, items: [
						'chips/ch32x035', 'hal/embassy', 'chips/ch32x035/pins-and-buses', 'chips/ch32x035/analog',
						'chips/ch32x035/timers-and-pwm', 'chips/ch32x035/usb', 'chips/ch32x035/usb-pd',
						'chips/ch32x035/power-and-clocks', 'chips/ch32x035/storage-and-watchdog',
						'chips/ch32x035/flash-budget', 'chips/ch32x035/option-bytes',
						'chips/ch32x035/pioc', 'chips/ch32x035/pioc-programs', 'chips/ch32x035/pioc-language',
					] },
					{ label: 'AG32 and FPGA', collapsed: true, items: [
						'hal/diretta-usb', 'hal/ag32', 'hal/processor', 'hal/interrupts', 'hal/timing', 'hal/memory', 'hal/verilog',
					] },
					{ label: 'D121', collapsed: true, items: [
						'chips/d121', 'hal/d121-buses', 'rust/i2c-touch',
						'chips/d121/psram', 'chips/d121/display', 'rust/graphics',
					] },
				] },
			],
			plugins: [starlightLinksValidator()],
		}),
	],
});
