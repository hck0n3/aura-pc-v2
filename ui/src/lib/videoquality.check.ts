// Self-check for `videoquality.ts`:
//
//     node --experimental-strip-types ui/src/lib/videoquality.check.ts
import { qualityName, videoQuality } from './videoquality.ts';

function ok(cond: boolean, what: string): void {
	if (!cond) throw new Error(what);
}

ok(videoQuality(1920, 800) === 1080, 'a wide film goes by its width');
ok(videoQuality(1080, 1920) === 1080, 'an upright one is no taller');
ok(videoQuality(640, 360) === 360, 'a plain one');
ok(videoQuality(0, 0) === 0, 'no picture yet');
const names = [2160, 1440, 1080, 720, 480].map(qualityName).join();
ok(names === '4K,2K,FullHD,HD,480p', names);
console.log('ok');
