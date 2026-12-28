// 시안 B · 한 층씩 내려가기: 패널 전체가 폴더 하나이다. 큰 것을 눌러 내려가고, 위의 자리를 눌러 올라간다.
import { useState } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { ROOT } from "../core";
import { Crumbs, FolderFacts, Frame, Level, Unseen, useAnalysis } from "../shared";

export function StorageB({ stage }: VariantProps) {
  const analysis = useAnalysis(stage);
  const [at, setAt] = useState(ROOT);
  return <Frame analysis={analysis}>
    <Crumbs at={at} onOpen={setAt} />
    <div className="st-scroll">
      {at.id !== ROOT.id && <FolderFacts node={at} />}
      <Level at={at} onOpen={setAt} />
      {at.id === ROOT.id && <Unseen />}
    </div>
  </Frame>;
}
