import { describe, expect, it } from "vitest";

import { openFailure } from "./openFailure";

describe("openFailure", () => {
  it.each([
    ["ERR_CONNECTION_REFUSED", "localhost:5173 에 연결할 수 없습니다."],
    ["ERR_NAME_NOT_RESOLVED", "localhost:5173 주소를 찾을 수 없습니다."],
    ["ERR_CONNECTION_TIMED_OUT", "localhost:5173 에서 답이 없습니다."],
    ["ERR_CERT_AUTHORITY_INVALID", "localhost:5173 의 인증서를 믿을 수 없습니다."],
    ["crashed", "페이지가 멈췄습니다."],
    ["ERR_TOO_MANY_REDIRECTS", "페이지를 열 수 없습니다: ERR_TOO_MANY_REDIRECTS (http://localhost:5173/a)"],
  ])("says %s in words", (code, words) => {
    expect(openFailure({ code, url: "http://localhost:5173/a" })).toContain(words);
  });
});
