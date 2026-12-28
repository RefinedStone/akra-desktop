/**
 * 끌어 놓은 파일의 경로를 셸의 인자 하나로 쓴다. 특별한 글자가 있으면 작은따옴표로 감싼다 (PowerShell 과 POSIX 셸).
 * PowerShell 은 둥근 작은따옴표(U+2018–U+201B)도 문자열의 끝으로 읽으므로 함께 두 번 쓴다.
 * 제어 문자가 있는 이름은 null 이다. 줄바꿈을 붙여넣으면 명령이 실행될 수 있다.
 */
export function shellPath(path: string, windows: boolean): string | null {
  if (!path || /\p{Cc}/u.test(path)) return null;
  if ((windows ? /^[\p{L}\p{N}_.:\\/+-]+$/u : /^[\p{L}\p{N}_./+-]+$/u).test(path)) return path;
  return `'${windows ? path.replace(/['\u2018-\u201B]/g, "$&$&") : path.replaceAll("'", "'\\''")}'`;
}

/** 새로 만든 파일을 지금 사용자만 읽고 쓰게 하는 명령이다. 따로 더한 다른 사용자의 권한은 지우지 않는다. Windows 는 PowerShell 의 명령이다. */
export function onlyMineCommand(path: string, windows: boolean): string | null {
  const file = shellPath(path, windows);
  return file && (windows ? `icacls ${file} /inheritance:r /grant:r "\${env:USERNAME}:F"` : `chmod 600 ${file}`);
}
