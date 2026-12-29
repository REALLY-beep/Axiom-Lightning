(async () => {
  if (document.pictureInPictureElement) {
    await document.exitPictureInPicture();
    return 'stopped';
  }
  if (!document.pictureInPictureEnabled) return 'unsupported';
  const videos = Array.from(document.querySelectorAll('video'))
    .filter(v => !v.disablePictureInPicture && v.readyState > 0 && v.videoWidth > 0)
    .sort((a,b) => Number(a.paused) - Number(b.paused) ||
      b.clientWidth * b.clientHeight - a.clientWidth * a.clientHeight);
  if (!videos.length) return 'empty';
  await videos[0].requestPictureInPicture();
  return 'pip';
})()
