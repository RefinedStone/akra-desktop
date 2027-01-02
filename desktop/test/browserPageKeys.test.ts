import { describe, expect, it } from "vitest";

import { pageKeyAction } from "../src/main/browserPageKeys";

const press = (code: string, keys: Partial<Record<"control" | "meta" | "alt" | "shift", boolean>> = {}, mac = false, type: "keyDown" | "keyUp" = "keyDown") =>
  pageKeyAction({ type, code, control: false, meta: false, alt: false, shift: false, ...keys }, mac);

describe("브라우저 페이지의 글쇠", () => {
  it("다시 읽고, 앞뒤로 가고, 패널을 닫는다", () => {
    expect([press("F5"), press("ArrowLeft", { alt: true }), press("ArrowRight", { alt: true }), press("KeyW", { control: true })]).toEqual(["reload", "back", "forward", "close"]);
  });

  it("macOS 에서는 Cmd 로 닫고, Option+화살표는 페이지의 것이다", () => {
    expect([press("KeyW", { meta: true }, true), press("KeyW", { control: true }, true), press("ArrowLeft", { alt: true }, true)]).toEqual(["close", null, null]);
  });

  it("다른 조합과 떼는 글쇠는 페이지가 받는다", () => {
    expect([press("KeyW"), press("ArrowLeft"), press("F5", { control: true }), press("F5", { shift: true }), press("KeyW", { control: true, alt: true }), press("F5", {}, false, "keyUp")]).toEqual([null, null, null, null, null, null]);
  });
});
