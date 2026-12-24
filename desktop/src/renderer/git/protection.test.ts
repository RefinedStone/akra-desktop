import { describe, expect, it } from "vitest";

import { protectionError, protectionFrom } from "./protection";

const raw = (policy: object, automatic = ["main", "prerelease"]) => JSON.stringify({ remote: "origin", url: "https://github.com/sample/widgets", automatic, policy });

describe("protectionFrom", () => {
  it("lists automatic, added and switched-off names once each", () => {
    const { reviewed, rows } = protectionFrom(raw({ reviewed: true, rules: ["release/*", "main"], disabled_automatic: ["prerelease"] }));
    expect(reviewed).toBe(true);
    expect(rows).toEqual([{ name: "main", kind: "automatic" }, { name: "release/*", kind: "added" }, { name: "prerelease", kind: "off" }]);
  });

  it("keeps a switched-off name protected when a rule names it", () => {
    expect(protectionFrom(raw({ reviewed: false, rules: ["main"], disabled_automatic: ["main"] }, ["main"])).rows).toEqual([{ name: "main", kind: "added" }]);
  });

  it("refuses an answer it cannot read", () => {
    expect(() => protectionFrom("{}")).toThrow("형식");
    expect(() => protectionFrom(raw({ reviewed: "yes", rules: [], disabled_automatic: [] }))).toThrow("형식");
  });
});

it("says what to do about a known refusal and keeps an unknown one", () => {
  expect(protectionError(new Error("the operator must review Akra branch protection first"))).toBe("보호 목록을 먼저 검토하십시오.");
  expect(protectionError(new Error("destination main is automatically protected"))).toContain("main 은(는) 보호 브랜치입니다.");
  expect(protectionError(new Error("remote or automatic protection changed; review again"))).toBe("remote or automatic protection changed; review again");
});
