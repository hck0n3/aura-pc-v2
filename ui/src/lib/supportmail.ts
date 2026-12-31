// A mail to Aura's support, already written to whom and about what, as Aura on Android does
// (`SupportContact.kt`). It opens in Gmail on the web: many computers have no mail app, and
// `openExternal` only opens web links. Nothing is sent from here.
//
// Pure, so `supportmail.check.ts` can run it under plain Node.
export const SUPPORT_EMAIL = 'aurahires@gmail.com';

export function supportMail(subject: string, body: string, version: string): string {
	const fields = { to: SUPPORT_EMAIL, su: `[Aura ${version}] ${subject}`, body };
	const query = Object.entries(fields).map(([k, v]) => `${k}=${encodeURIComponent(v)}`);
	return `https://mail.google.com/mail/?view=cm&fs=1&${query.join('&')}`;
}
