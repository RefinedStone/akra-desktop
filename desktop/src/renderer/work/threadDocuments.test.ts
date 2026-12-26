import { expect, it } from "vitest";

import { pullRequestDocuments } from "./threadDocuments";

it("reads the pull requests that Claude Code recorded, the latest first", () => {
  const url = (path: string) => `https://github.com/${path}`;
  const found = pullRequestDocuments({ akraPullRequests: [url("a/b/pull/1"), url("a/b/pull/12"), url("a/b/issues/3"), "javascript:alert(1)//a/b/pull/4", 5] });
  expect(found?.map(({ title, key }) => [title, key])).toEqual([["a/b PR #12", url("a/b/pull/12")], ["a/b PR #1", url("a/b/pull/1")]]);
  expect(pullRequestDocuments({ akraPullRequests: [] })).toEqual([]);
  // 옛 host 는 PR 을 모른다. 없다고 말하지 않는다.
  expect(pullRequestDocuments({})).toBeNull();
  expect(pullRequestDocuments(undefined)).toBeNull();
});
