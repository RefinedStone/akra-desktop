import { expect, it } from "vitest";

import { putBackLater } from "../src/renderer/session/undoOrder";

it("keeps the first order however the removed items come back", () => {
  const orders = [["a", "b", "c"], ["a", "c", "b"], ["b", "a", "c"], ["b", "c", "a"], ["c", "a", "b"], ["c", "b", "a"]];
  for (const [round, removed] of orders.entries()) {
    for (const restored of orders) {
      const id = (entry: string) => `${round}-${restored.join("")}-${entry}`;
      let list = ["a", "b", "c"];
      const back = new Map<string, (current: readonly string[]) => string[]>();
      for (const item of removed) {
        back.set(item, putBackLater(list, item, id));
        list = list.filter((entry) => entry !== item);
      }
      list.push("new");
      for (const item of restored) list = back.get(item)!(list);
      expect(list).toEqual(["a", "b", "c", "new"]);
    }
  }
});
