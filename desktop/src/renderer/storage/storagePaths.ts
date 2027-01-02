import type { StorageCleanupItem } from "./storageTypes";

const separatorOf = (path: string): string => /^(?:[A-Za-z]:\\|\\\\)/.test(path) ? "\\" : "/";

/** 드라이브의 맨 위에서 이름을 이어 전체 경로를 만든다. */
export function joinPath(root: string, names: readonly string[]): string {
  const separator = separatorOf(root);
  return names.reduce((path, name) => path.endsWith(separator) ? path + name : path + separator + name, root);
}

/** 이름이 같은 폴더를 구별할 만큼만 뒤를 남긴 경로이다. 적어도 `least` 개의 이름을 남긴다. */
export function shortPaths(paths: readonly string[], least: number): string[] {
  const names = paths.map(path => path.split(separatorOf(path)).filter(Boolean));
  const tail = (index: number, count: number) => names[index]!.slice(-count).join(separatorOf(paths[index]!));
  return paths.map((path, index) => {
    for (let count = least; count < names[index]!.length; count++) {
      const short = tail(index, count);
      if (!paths.some((_, other) => other !== index && tail(other, count) === short)) return short;
    }
    return path;
  });
}

/** 따옴표 안에서 셸이 바꾸지 않는 글자만 있는 경로이다. 역슬래시는 Windows 의 경로에서만 안전하다. */
const isPlain = (path: string) => (separatorOf(path) === "\\" ? /^[\p{L}\p{M}\p{N} ._\-:/\\()@+=,~#[\]]+$/u : /^[\p{L}\p{M}\p{N} ._\-:/()@+=,~#[\]]+$/u).test(path);

/** 사람이 직접 이 폴더를 비울 때 쓰는 공식 명령이다. Akra 는 실행하지 않는다. 공식 명령을 모르거나 경로를 안전하게 감쌀 수 없으면 없다. */
export function cleanupCommand({ node, path, main_checkout }: StorageCleanupItem): string | null {
  if (!isPlain(path)) return null;
  if (node.classification.some(({ kind }) => kind === "candidate_target")) {
    return `cargo clean --manifest-path "${path.slice(0, -node.name.length)}Cargo.toml" --target-dir "${path}"`;
  }
  return main_checkout && isPlain(main_checkout) ? `git -C "${main_checkout}" worktree remove "${path}"` : null;
}
