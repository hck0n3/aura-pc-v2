// Self-check for the URL rewrites in `thumb.ts`. Plain node, like the other checks here:
//
//     node --experimental-strip-types ui/src/lib/thumb.check.ts
//
// Prints "ok" and exits 0, or throws on the first broken invariant. Not imported by the app.
import { smallFrame, thumb } from './thumb.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(`FAIL: ${what}`);
}

// The shape WEB_REMIX hands out for a video, /player included: 400x225 or 426x240, and the `sqp`
// crop is signed, so it can't be asked for bigger.
const video =
	'https://i.ytimg.com/vi/PtHEr7siapo/sddefault.jpg?sqp=-oaymwEWCJADEOEBIAQqCghqEJQEGHgg6AJIWg&rs=x';
const large = 'https://i.ytimg.com/vi/PtHEr7siapo/maxresdefault.jpg';
for (const px of [400, 720, 1200])
	ok(thumb(video, px) === `${large}#${video}`, 'a big slot asks for the 1280x720 frame (#425)');
ok(smallFrame(thumb(video, 1200)!) === video, 'and knows the one to go back to');
ok(thumb(video, 200) === video, 'a small slot keeps the thumb YouTube sent');
ok(
	thumb(large, 96) === 'https://i.ytimg.com/vi/PtHEr7siapo/mqdefault.jpg',
	'a row does not decode a whole 1280x720 frame'
);
ok(smallFrame(large) === undefined, 'nothing to go back to when nothing was sent along');
ok(
	thumb('https://is1-ssl.mzstatic.com/image/thumb/a/1.jpg/1200x1200bb.jpg', 120) ===
		'https://is1-ssl.mzstatic.com/image/thumb/a/1.jpg/120x120bb.jpg',
	"Apple's covers are resized too"
);
ok(
	thumb('https://lh3.googleusercontent.com/x=w120-h120-l90-rj', 720) ===
		'https://lh3.googleusercontent.com/x=w720-h720-l90-rj',
	'album art is still resized in its URL'
);
ok(thumb('https://yt3.ggpht.com/y=s176', 400) === 'https://yt3.ggpht.com/y=s400', '=s art too');

console.log('ok');
