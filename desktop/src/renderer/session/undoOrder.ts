const ranks = new Map<string, number>();

/**
 * 목록에서 뺄 것을 제자리에 다시 넣는 함수를 준다. 빼기 전에 부른다. 여러 개를 어떤 차례로 되돌려도 처음 순서가 된다.
 * 새 항목이 끝에만 더해지는 목록에 쓴다.
 */
export function putBackLater<T>(list: readonly T[], item: T, id: (entry: T) => string): (current: readonly T[]) => T[] {
  for (const entry of list) if (!ranks.has(id(entry))) ranks.set(id(entry), ranks.size);
  const rank = ranks.get(id(item))!;
  return (current) => current.toSpliced(current.findLastIndex((entry) => (ranks.get(id(entry)) ?? Infinity) < rank) + 1, 0, item);
}
