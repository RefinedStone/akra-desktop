import { useEffect, useState } from "react";

import { type AnswerFiles, findWrittenFile } from "../conversation/answerFile";
import { turnMoment } from "../conversation/transcript";
import { isRemoteExecution } from "../session/akraExecution";
import type { DesktopStore } from "../session/desktopStore";
import { writtenNames } from "./threadFiles";

const NONE: ReadonlyMap<string, string> = new Map();

/** 답이 코드로 적은 문서의 이름과, 이 PC 에 있는 그 파일의 경로이다. */
export function useWrittenDocuments(store: DesktopStore, files: AnswerFiles | undefined, refresh: number): ReadonlyMap<string, string> {
  const folder = store(({ transcript }) => transcript && !isRemoteExecution(transcript.execution) ? transcript.cwd : null);
  const turn = store(({ transcript }) => turnMoment(transcript));
  // "새로 고침" 전에는 답의 링크와 같은 값이다. 같은 이름을 두 번 찾지 않는다.
  const moment = refresh ? `${turn} ${refresh}` : turn;
  // 이름에는 줄바꿈이 없다. 글이 흐르는 동안 다시 그리지 않게 글 하나로 비교한다.
  const names = store(({ transcript }) => transcript ? writtenNames(transcript.turns).join("\n") : "");
  const [read, setRead] = useState({ folder, found: NONE });
  useEffect(() => {
    if (!folder || !files || !names) return;
    let current = true;
    void Promise.all(names.split("\n").map(async (name) => [name, await findWrittenFile({ folder, files, moment }, name)] as const))
      .then((pairs) => { if (current) setRead({ folder, found: new Map(pairs.filter((pair): pair is [string, string] => pair[1] !== null)) }); });
    return () => { current = false; };
  }, [folder, files, names, moment]);
  return read.folder === folder ? read.found : NONE;
}
