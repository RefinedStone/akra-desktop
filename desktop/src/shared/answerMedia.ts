/** Electron 이 재생하는 형식의 이름이다. 재생하지 못하면 화면이 파일 관리자를 보여 준다. */
export const isMedia = (path: string): boolean => /\.(mp4|m4v|webm|mov|mp3|m4a|wav|ogg|flac)$/i.test(path);
