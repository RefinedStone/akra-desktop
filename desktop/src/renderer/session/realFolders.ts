// 링크를 거친 폴더의 실제 경로이다. git 과 Gateway 는 실제 경로로 답하고, 스레드의 폴더는 사람이 연 글 그대로이다.
// 두 글을 그대로 견주면 같은 폴더를 다른 폴더로 본다.
import { create } from "zustand";

import type { AkraBridge } from "../../shared/bridge";

/** 받은 글과 실제 경로가 다른 폴더만 있다. */
export type RealFolders = Readonly<Record<string, string>>;
export const useRealFolders = create<RealFolders>(() => ({}));
export const realFolder = (known: RealFolders, folder: string): string => known[folder] ?? folder;

// shortcut: 한 번 물은 폴더는 다시 묻지 않는다. 앱을 켠 동안 링크가 다른 곳을 가리키게 바꾸면 다시 켜야 안다.
const asked = new Map<string, Promise<void>>();

/** 모르는 폴더만 묻고, 모두 알 때까지 기다린다. 묻지 못하면 받은 글로 견주고 다음에 다시 묻는다. */
export async function learnRealFolders(folders: readonly string[]): Promise<void> {
  const unknown = [...new Set(folders)].filter((folder) => !asked.has(folder));
  if (unknown.length > 0) {
    const asking = ask(unknown).catch(() => { for (const folder of unknown) asked.delete(folder); });
    for (const folder of unknown) asked.set(folder, asking);
  }
  await Promise.all(folders.map((folder) => asked.get(folder)));
}

async function ask(folders: readonly string[]): Promise<void> {
  const { akra } = (globalThis as unknown as { window: { akra: Pick<AkraBridge, "realFolders"> } }).window;
  const real = await akra.realFolders(folders);
  const linked = folders.flatMap((folder, index) => real[index] !== undefined && real[index] !== folder ? [[folder, real[index]] as const] : []);
  if (linked.length > 0) useRealFolders.setState(Object.fromEntries(linked));
}
