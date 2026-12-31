// 뜻으로 찾는 검색 모델을 한 번 받는다 (plan 65 V2, #4664). 사람이 설정에서 받겠다고 답한 뒤에만 받는다.
// Gateway 는 `$AKRA_HOME/search-model/<커밋>/` 이 있고 `removing` 이 없으면 다 받은 모델로 본다. 그래서 다른 이름의 폴더에
// 받아 모두 확인한 뒤에 이름을 바꾼다. 대화의 글은 보내지 않는다: 정해진 주소의 파일을 읽기만 한다.
import { mkdir, mkdtemp, readdir, rename, rm, stat, statfs, writeFile } from "node:fs/promises";
import { join } from "node:path";

import type { SearchModelFailure, SearchModelState } from "../shared/bridge";
import { copyVerifiedRelease, type DownloadPace, ReleaseMismatch } from "./verifiedReleaseDownload";

export interface SearchModelRelease {
  readonly commit: string;
  readonly files: readonly { readonly name: string; readonly source: string; readonly bytes: number; readonly sha256: string }[];
  /** 받은 뒤에도 남아야 하는 디스크의 바이트이다. Gateway 가 이 모델로 만드는 자료도 여기에 든다. */
  readonly spare: number;
  /** 끊기거나 멈추면 받은 데서부터 이어 받는다. */
  readonly pace: DownloadPace;
}

const COMMIT = "761b726dd34fb83930e26aab4e9ac3899aa1fa78";
const from = (path: string) => `https://huggingface.co/${path}`;

/**
 * Gateway 도 같은 커밋, 크기, SHA-256 만 쓴다. 모델은 intfloat/multilingual-e5-small (MIT) 이고, `model.onnx` 는 Xenova 가 그것을 줄인
 * 파일이다. 무게가 7비트라서 VNNI 가 없는 x86 에서도 같은 벡터가 나온다. intfloat 의 int8 파일은 그렇지 않다.
 */
export const SEARCH_MODEL: SearchModelRelease = {
  commit: COMMIT,
  files: [
    { name: "model.onnx", source: from(`Xenova/multilingual-e5-small/resolve/${COMMIT}/onnx/model_quantized.onnx`), bytes: 118_308_185, sha256: "f80102d3f2a1229f387d3c81909990d8945513e347b0eab049f7de3c6f98c193" },
    { name: "tokenizer.json", source: from("intfloat/multilingual-e5-small/resolve/614241f622f53c4eeff9890bdc4f31cfecc418b3/tokenizer.json"), bytes: 17_082_730, sha256: "0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39" },
  ],
  spare: 200_000_000,
  pace: { stallMs: 20_000, retryWaitsMs: [1_000, 2_000, 4_000, 8_000, 16_000] },
};

const STAGE = ".stage-";
/** 이보다 오래된 받던 폴더는 앱이 도중에 끝나 남은 것이다. 그 안이면 다른 Akra 앱이 받는 중일 수 있다. */
const STALE_MS = 24 * 60 * 60 * 1000;

const exists = (path: string) => stat(path).then(() => true, () => false);

function failureOf(error: unknown): SearchModelFailure {
  if (error instanceof ReleaseMismatch) return "mismatch";
  const { code, path } = error as NodeJS.ErrnoException;
  if (code === "ENOSPC" || code === "EDQUOT") return "space";
  return path === undefined ? "network" : "files";
}

export class SearchModel {
  private running: { readonly stop: AbortController; received: number } | null = null;
  private failure: SearchModelFailure | null = null;
  private readonly folder: string;
  /** 지우기로 했지만 아직 다 지우지 못했다는 표시이다. 앱이나 Gateway 가 다시 켜져도 남는다. */
  private readonly removing: string;
  private readonly total: number;

  constructor(private readonly root: string, private readonly changed: (state: SearchModelState) => void, private readonly release = SEARCH_MODEL) {
    this.folder = join(root, release.commit);
    this.removing = join(root, "removing");
    this.total = release.files.reduce((sum, file) => sum + file.bytes, 0);
  }

  async get(): Promise<SearchModelState> {
    const state = this.running ? "downloading" : !await exists(this.folder) ? "absent" : await exists(this.removing) ? "removing" : "ready";
    return { state, received: this.running?.received ?? 0, total: this.total, needed: this.total + this.release.spare, failure: this.failure };
  }

  private async announce(): Promise<void> {
    this.changed(await this.get());
  }

  /** 다 받거나, 멈추거나, 되지 않으면 끝난다. 되지 않은 까닭은 `failure` 에 있다. */
  async download(): Promise<void> {
    if (this.running) return;
    const run = this.running = { stop: new AbortController(), received: 0 };
    this.failure = null;
    try {
      await this.announce();
      await this.receive(run);
    } catch (error) {
      if (!run.stop.signal.aborted) {
        this.failure = failureOf(error);
        console.warn("[akra] search model download failed", { failure: this.failure, received: run.received }, error);
      }
    } finally {
      this.running = null;
      await this.announce();
    }
  }

  private async receive(run: { readonly stop: AbortController; received: number }): Promise<void> {
    if (await exists(this.folder)) return;
    await mkdir(this.root, { recursive: true, mode: 0o700 });
    const { bavail, bsize } = await statfs(this.root);
    if (bavail * bsize < this.total + this.release.spare) throw Object.assign(new Error("Not enough disk space for the search model"), { code: "ENOSPC" });
    const stage = await mkdtemp(join(this.root, STAGE));
    try {
      let told = 0;
      let before = 0;
      const onBytes = (received: number) => {
        run.received = before + received;
        // 처음부터 다시 받으면 줄어든다.
        if (Math.abs(run.received - told) < this.total / 100) return;
        told = run.received;
        void this.announce();
      };
      for (const { name, ...receipt } of this.release.files) {
        await copyVerifiedRelease(receipt, stage, join(stage, name), { signal: run.stop.signal, pace: this.release.pace, onBytes });
        before += receipt.bytes;
      }
      run.stop.signal.throwIfAborted();
      try {
        await rename(stage, this.folder);
      } catch (error) {
        // 다른 Akra 앱이 먼저 받았으면 그것을 쓴다. 그 앱에서 지우기로 한 표시도 그대로 둔다.
        if (await exists(this.folder)) return;
        throw error;
      }
      // 폴더 없이 남아 있던 표시이다. 두면 새로 받은 모델이 지워진다.
      await rm(this.removing, { force: true });
    } finally {
      await rm(stage, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }).catch(() => undefined);
    }
  }

  /** 받던 것은 지운다. */
  stop(): void {
    this.running?.stop.abort();
  }

  /** 지우기로 했다고 적는다. Gateway 가 모델을 놓은 뒤에 `remove` 를 부른다. */
  async discard(): Promise<void> {
    if ((await this.get()).state !== "ready") return;
    this.failure = await writeFile(this.removing, "").then(() => null, () => "files" as const);
    await this.announce();
  }

  /** 지우기로 한 모델만 지운다. 다 지우지 못하면 표시가 남아 다음에 이어서 지운다. */
  async remove(): Promise<void> {
    if ((await this.get()).state !== "removing") return;
    try {
      await rm(this.folder, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
      this.failure = null;
      // 폴더가 없으면 표시는 뜻이 없다. 남아도 다음 받기가 지운다.
      await rm(this.removing, { force: true }).catch(() => undefined);
    } catch {
      this.failure = "files";
    }
    await this.announce();
  }

  /** 앱이 받다가 끝나 남은 것을 지운다. 앱을 켤 때 한 번 부른다. */
  async clean(): Promise<void> {
    for (const name of await readdir(this.root).catch(() => [])) {
      const path = join(this.root, name);
      const made = name.startsWith(STAGE) && await stat(path).then((file) => file.mtimeMs, () => null);
      if (typeof made === "number" && Date.now() - made > STALE_MS) await rm(path, { recursive: true, force: true }).catch(() => undefined);
    }
  }
}
