// 문장 안에 굵은 글이나 단추가 있을 때 쓴다 (plan 60 §4.1). 값의 자리는 언어마다 다르다. 글만 있으면 `t` 를 쓴다.
// JSX 를 쓰지 않는다: node 쪽 시험도 이 파일을 읽는다.
import { createElement, Fragment, type ReactNode } from "react";

import { entryOf, fill, type Key, type Values } from "../../shared/i18n";

export function T<K extends Key>({ k, values }: { k: K; values: Values<K, ReactNode>[0] }) {
  return createElement(Fragment, null, ...fill<ReactNode>(entryOf(k), values ?? {}));
}
