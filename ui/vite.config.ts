import tailwindcss from '@tailwindcss/vite';
import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

export default defineConfig({
	server: {
		port: 5183,
		strictPort: true
	},
	plugins: [
		{
			name: 'aura-dev-referrer-policy',
			configureServer(server) {
				server.middlewares.use((_req, res, next) => {
					res.setHeader('Referrer-Policy', 'no-referrer');
					next();
				});
			}
		},
		tailwindcss(),
		sveltekit({
			alias: { '$lib': 'src/lib' },
			compilerOptions: {
				// Force runes mode for the project, except for libraries. Can be removed in svelte 6.
				runes: ({ filename }) => filename.split(/[/\\]/).includes('node_modules') ? undefined : true
			},
			// SPA fallback so the dynamic /playlist/[id] route resolves on direct load. context/18.
			adapter: adapter({ fallback: 'index.html' }),
			// Text from outside (titles, lyrics, names) can never run as a script in the app's own window. It
			// lives in the page, not in tauri.conf.json: that one would also reach the hidden player webview,
			// which needs inline script (src-tauri/src/webview.rs).
			csp: {
				mode: 'hash',
				directives: { 'script-src': ['self'], 'object-src': ['none'], 'base-uri': ['self'] }
			}
		})
	]
});
