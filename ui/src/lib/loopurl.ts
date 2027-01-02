/** An address a `<video>` can play these mp4 bytes from. WebKitGTK reads a blob of several megabytes in
 *  pieces and now and then gets one wrong, which ends the video with a decoding error, so on Linux the
 *  bytes go in the address itself. Release it with `URL.revokeObjectURL`, which ignores that kind. */
export async function loopUrl(bytes: ArrayBuffer): Promise<string> {
	const video = new Blob([bytes], { type: 'video/mp4' });
	if (!navigator.userAgent.includes('Linux')) return URL.createObjectURL(video);
	return new Promise((resolve, reject) => {
		const reader = new FileReader();
		reader.onload = () => resolve(reader.result as string);
		reader.onerror = () => reject(reader.error);
		reader.readAsDataURL(video);
	});
}
