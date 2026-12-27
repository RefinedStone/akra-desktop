import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";

import type { TurnStatus } from "../../shared/protocol/generated/v2/TurnStatus";
import { AnswerFilesContext } from "./answerFile";
import { GeneratedImage } from "./GeneratedImage";
import { ReadImageContext } from "./SavedImage";
import type { GeneratedImageItem } from "./turnBlocks";

const LOCAL = { folder: "C:/work", files: { open: () => undefined, edit: () => undefined, readDocument: async () => "", mediaUrl: async () => "", readImage: async () => "", find: async () => [] } };
/** 1600×900 PNG 의 처음 24 바이트이다. */
const PNG = "iVBORw0KGgoAAAANSUhEUgAABkAAAAOE";
const draw = (item: object, turnStatus: TurnStatus = "completed", local: typeof LOCAL | null = LOCAL) => renderToStaticMarkup(createElement(AnswerFilesContext.Provider, { value: local },
  createElement(GeneratedImage, { turnStatus, item: { type: "imageGeneration", id: "m", status: "completed", failure: null, ...item } as unknown as GeneratedImageItem })));

it("draws the image of the record at its size, also without a local file", () => {
  expect(draw({ result: PNG }, "completed", null)).toContain("aspect-ratio:1600 / 900");
});

it("keeps the place of an image that came as a reference, and uses the file when no one can read it", () => {
  const imageRef = { turnId: "t", itemId: "m", index: 0, width: 1600, height: 900, sourceKey: null };
  const drawn = renderToStaticMarkup(createElement(ReadImageContext.Provider, { value: async () => "" },
    createElement(GeneratedImage, { turnStatus: "completed", item: { type: "imageGeneration", id: "m", status: "completed", failure: null, imageRef } as unknown as GeneratedImageItem })));
  expect(drawn).toContain("aspect-ratio:1600 / 900");
  expect(draw({ imageRef, savedPath: "C:/work/a.png" })).toContain("picture-loading");
  expect(draw({ imageRef })).toContain("기록에 그림이 없습니다");
});

it("falls back to the saved file, and says why there is no image", () => {
  expect(draw({ fileId: "f", savedPath: "C:/work/a.png" })).toContain("picture-loading");
  expect(draw({ fileId: "f", savedPath: "C:/work/a.png" }, "completed", null)).toContain("기록에 그림이 없습니다");
  expect(draw({ result: "", status: "in_progress" }, "inProgress")).toContain("만드는 중");
  expect(draw({ result: "", status: "in_progress" }, "interrupted")).toContain("만들지 못했습니다");
  expect(draw({ result: "", status: "failed", failure: { type: "usageLimitExceeded" } })).toContain("사용량 한도");
});
