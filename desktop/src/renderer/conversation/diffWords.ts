// `@pierre/diffs` 가 diff 안에 스스로 그리는 글이다. 이 글은 앱의 번역 표를 거치지 않으므로 여기에서 넣는다. diff 를 그리는 파일이 불러온다.
import { i18n } from "@pierre/diffs";

import { language, t } from "../../shared/i18n";

i18n.set({ locale: language(), messages: { noNewlineAtEndOfFile: t("conversation.noFinalNewline"), expandLine: t("conversation.showWholeLine") } });
