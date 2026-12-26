// 표준 마크다운은 `**“말”**은` 을 굵은 글로 보지 않는다: 문장부호 뒤의 `**` 는 뒤가 빈칸이나 문장부호일 때만 닫는다.
// 한국어는 조사를 붙여 쓰므로 `**` 가 글자로 남는다. 한쪽이 한글이면 문장부호 옆에서도 열고 닫는다.
// `*` 하나와 `/` 옆의 `**` 는 바꾸지 않는다: `a.*와 b.*`, `src/**와 test/**` 는 경로이다.
import type { Data, Processor } from "unified";

type Extension = NonNullable<Data["micromarkExtensions"]>[number];
type Construct = Extract<NonNullable<NonNullable<Extension["text"]>[number]>, { tokenize: unknown }>;
type Context = ThisParameterType<Construct["tokenize"]>;

const ASTERISK = 42;
/** 한글 음절과 자모이다. 음수와 null 은 줄 끝과 글의 끝이다. */
const isHangul = (code: number | null) => code !== null && ((code >= 0xac00 && code <= 0xd7a3) || (code >= 0x3131 && code <= 0x318e));
const SLASH = 47;
/** `**` 와 붙어 있는 글자이다. 빈칸, 줄 끝, 경로의 `/` 는 아니다. */
const touches = (code: number | null) => code !== null && code > 32 && code !== SLASH && !/\s/.test(String.fromCharCode(code));

const standard = (context: Context): Construct =>
  [context.parser.constructs.text?.[ASTERISK]].flat().find((each): each is Construct => each !== undefined && each !== attention)!;

const attention: Construct = {
  name: "attention",
  resolveAll: (events, context) => standard(context).resolveAll!(events, context),
  tokenize(effects, ok, nok) {
    const before = this.previous;
    return standard(this).tokenize.call(this, effects, (after) => {
      const run = this.events.at(-1)![1];
      if (run.end.offset - run.start.offset >= 2) {
        if (isHangul(after) && touches(before)) run._close = true;
        if (isHangul(before) && touches(after)) run._open = true;
      }
      return ok(after);
    }, nok);
  },
};

export function koreanEmphasis(this: Processor): void {
  const data = this.data();
  (data.micromarkExtensions ??= []).push({ text: { [ASTERISK]: attention } });
}
