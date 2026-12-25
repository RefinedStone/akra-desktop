import { vi } from "vitest";

/**
 * `vi.waitFor` 의 기본 한도이다. vitest 의 기본값 1 초는 설정으로 바꿀 수 없고, CI 에서 파일과 잠금을 쓰는 시험에 모자란다.
 * 한도를 적은 호출은 그 값을 쓴다. 조건이 맞으면 바로 끝나므로 통과하는 시험은 느려지지 않는다.
 */
const WAIT_TIMEOUT_MS = 10_000;

const { waitFor } = vi;
vi.waitFor = (callback, options) =>
  waitFor(callback, typeof options === "number" ? options : { timeout: WAIT_TIMEOUT_MS, ...options });
