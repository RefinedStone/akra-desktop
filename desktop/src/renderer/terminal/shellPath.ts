/**
 * 끌어 놓은 파일의 경로를 셸의 인자 하나로 쓴다. 특별한 글자가 있으면 작은따옴표로 감싼다 (PowerShell 과 POSIX 셸).
 * 제어 문자가 있는 이름은 null 이다. 줄바꿈을 붙여넣으면 명령이 실행될 수 있다.
 */
export function shellPath(path: string, windows: boolean): string | null {
  if (!path || /\p{Cc}/u.test(path)) return null;
  if ((windows ? /^[\p{L}\p{N}_.:\\/+-]+$/u : /^[\p{L}\p{N}_./+-]+$/u).test(path)) return path;
  return `'${path.replaceAll("'", windows ? "''" : "'\\''")}'`;
}
