// 한글은 글자가 되는 동안 다른 글자를 거친다. "터미널"을 치면 "텀"과 "터민"을 지난다. 그때마다 목록이 비었다가 돌아오지 않게,
// 치는 중인 마지막 글자는 자모로 견준다.
// 번역 안 함: 자모
const FIRST = [..."ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ"];
// 번역 안 함: 자모
const VOWEL = "ㅏ ㅐ ㅑ ㅒ ㅓ ㅔ ㅕ ㅖ ㅗ ㅗㅏ ㅗㅐ ㅗㅣ ㅛ ㅜ ㅜㅓ ㅜㅔ ㅜㅣ ㅠ ㅡ ㅡㅣ ㅣ".split(" ");
// 번역 안 함: 자모
const LAST = " ㄱ ㄲ ㄱㅅ ㄴ ㄴㅈ ㄴㅎ ㄷ ㄹ ㄹㄱ ㄹㅁ ㄹㅂ ㄹㅅ ㄹㅌ ㄹㅍ ㄹㅎ ㅁ ㅂ ㅂㅅ ㅅ ㅆ ㅇ ㅈ ㅊ ㅋ ㅌ ㅍ ㅎ".split(" ");

/** 두벌식으로 친 차례의 자모이다. */
const keys = (text: string): string => text.replace(/[\uac00-\ud7a3]/g, (letter) => {
  const code = letter.charCodeAt(0) - 0xac00;
  return FIRST[Math.floor(code / 588)]! + VOWEL[Math.floor(code / 28) % 21]! + LAST[code % 28]!;
});

/**
 * `exact` 에 맞는 항목이다. 하나도 없고 찾는 글이 한글로 끝나면, 그 글을 치는 중인 것으로 보고 `text` 에서 찾는다.
 * 맞는 것이 있으면 늘리지 않는다: "설"로 찾은 "설정"에 "서류"를 섞지 않는다.
 */
export function typedFilter<T>(items: readonly T[], query: string, exact: (item: T) => boolean, text: (item: T) => string): T[] {
  const found = items.filter(exact);
  if (found.length > 0 || !/[\u3131-\u3163\uac00-\ud7a3]$/.test(query)) return found;
  const words = query.trim().toLowerCase().split(/\s+/), typing = words.pop()!;
  const done = [...words, typing.slice(0, -1)], pressed = keys(typing);
  return items.filter((item) => {
    const whole = text(item).toLowerCase();
    return done.every((word) => whole.includes(word)) && keys(whole).includes(pressed);
  });
}
