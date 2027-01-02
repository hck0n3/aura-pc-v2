// Self-check for `newsitems.ts`:
//
//     node --experimental-strip-types ui/src/lib/newsitems.check.ts
import { newsItems } from './newsitems.ts';

const same = (body: string, want: [string, string][], what: string) => {
	const got = JSON.stringify(newsItems(body).map((i) => [i.title, i.text]));
	if (got !== JSON.stringify(want)) throw new Error(`FAIL: ${what}: ${got}`);
};

same(
	'## Beta 1.6.0-rc.12\r\n\r\n- **Cola infinita:** ya no repite.\r\n- **Buscador:** sugiere.\r\n\r\nEs una prueba.',
	[['Cola infinita', 'ya no repite.'], ['Buscador', 'sugiere.']],
	'a beta'
);
same('- 1. **Tu nube:** con `carpetas` y [más](https://x).', [['Tu nube', 'con carpetas y más.']], 'numbered');
same('- Sin nombre: pero **útil**', [['', 'Sin nombre: pero útil']], 'no title');
same('Solo texto', [], 'nothing to list');
same('', [], 'empty');
console.log('ok');
