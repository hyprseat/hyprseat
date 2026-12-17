// @ts-check
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

// Published on GitHub Pages by .github/workflows/site.yml: https://hyprseat.github.io/hyprseat/
export default defineConfig({
	site: 'https://hyprseat.github.io',
	base: '/hyprseat',
	integrations: [
		starlight({
			title: 'Hyprseat',
			description: 'One computer, more users at once, all on bare metal: dynamic multiseat for Hyprland.',
			logo: { light: './src/assets/logo-light.svg', dark: './src/assets/logo-dark.svg', alt: 'Hyprseat' },
			favicon: '/favicon.svg',
			defaultLocale: 'root',
			locales: {
				root: { label: 'English', lang: 'en' },
				it: { label: 'Italiano', lang: 'it' },
			},
			social: [{ icon: 'github', label: 'GitHub', href: 'https://github.com/hyprseat/hyprseat' }],
			editLink: { baseUrl: 'https://github.com/hyprseat/hyprseat/edit/main/site/' },
			customCss: ['./src/styles/hyprseat.css'],
			lastUpdated: true,
			sidebar: [
				{
					label: 'Start',
					translations: { it: 'Per cominciare' },
					items: [
						{ slug: 'start/install' },
						{ slug: 'start/quick-start' },
						{ slug: 'start/concepts' },
					],
				},
				{
					label: 'Guides',
					translations: { it: 'Guide' },
					items: [
						{ slug: 'guides/app' },
						{ slug: 'guides/seats' },
						{ slug: 'guides/devices' },
						{ slug: 'guides/setups' },
						{ slug: 'guides/login-screen' },
					],
				},
				{
					label: 'Reference',
					translations: { it: 'Riferimento' },
					items: [
						{ slug: 'reference/commands' },
						{ slug: 'reference/settings' },
						{ slug: 'reference/runtime-pieces' },
						{ slug: 'reference/colours' },
						{ slug: 'reference/service' },
					],
				},
				{
					label: 'Help',
					translations: { it: 'Aiuto' },
					items: [
						{ slug: 'help/troubleshooting' },
						{ slug: 'help/security' },
						{ slug: 'help/uninstall' },
					],
				},
			],
		}),
	],
});
