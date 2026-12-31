// Self-check for the support mail (`supportmail.ts`):
//     node --experimental-strip-types ui/src/lib/supportmail.check.ts
import { SUPPORT_EMAIL, supportMail } from './supportmail.ts';

const url = new URL(supportMail('Report & ideas', 'What happened?\n\nAura on Windows', '1.6.1'));
const field = (k: string) => url.searchParams.get(k);
if (url.origin !== 'https://mail.google.com') throw new Error('FAIL: a web link');
if (field('to') !== SUPPORT_EMAIL) throw new Error('FAIL: written to support');
if (field('su') !== '[Aura 1.6.1] Report & ideas') throw new Error('FAIL: subject');
if (field('body') !== 'What happened?\n\nAura on Windows') throw new Error('FAIL: body');
console.log('ok');
