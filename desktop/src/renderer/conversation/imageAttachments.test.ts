import { describe, expect, it, vi } from "vitest";

import { watchUnsaved } from "../session/unsavedEdits";
import { changeImages, MAX_IMAGE_BYTES, MAX_IMAGES, pastedFiles, reattachImages, refuseAttachment, useImageDrafts, withoutSent } from "./imageAttachments";

describe("image attachments (#2838)", () => {
  it("accepts images within the limits and says why it refuses others", () => {
    expect(refuseAttachment({ name: "a.png", type: "image/png", size: 10 }, 0)).toBeNull();
    expect(refuseAttachment({ name: "a.txt", type: "text/plain", size: 10 }, 0)).toContain("이미지만");
    expect(refuseAttachment({ name: "logo.svg", type: "image/svg+xml", size: 10 }, 0)).toContain("이미지만");
    expect(refuseAttachment({ name: "big.png", type: "image/png", size: MAX_IMAGE_BYTES + 1 }, 0)).toContain("MB 까지");
    expect(refuseAttachment({ name: "b.png", type: "image/png", size: 10 }, MAX_IMAGES)).toContain(`${MAX_IMAGES}개까지`);
  });

  it("takes the text of a copied table, not the picture of it", () => {
    const pasted = (text: string, ...files: string[]) => pastedFiles(files.map((name) => new File(["x"], name)), text).map((file) => file.name);
    expect(pasted("이름\t금액\r\n가\t100\r\n", "image.png")).toEqual([]);
    expect(pasted("100\r\n", "image.png")).toEqual([]);
    expect(pasted("https://example.com/a\r\n", "image.png")).toEqual([]);
    // 화면 갈무리, 브라우저의 그림 복사, macOS 의 Finder 에서 복사한 파일이다.
    expect(pasted("", "image.png")).toEqual(["image.png"]);
    expect(pasted("https://example.com/cat.png", "image.png")).toEqual(["image.png"]);
    expect(pasted("a.png\rb c.pdf", "a.png", "b c.pdf")).toEqual(["a.png", "b c.pdf"]);
  });

  it("removes only the sent attachments and keeps ones added while sending", () => {
    const image = (id: string) => ({ id, name: `${id}.png`, url: "data:image/png;base64," });
    const sent = [image("a"), image("b")];
    expect(withoutSent([image("a"), image("b"), image("c")], sent).map((item) => item.id)).toEqual(["c"]);
    expect(withoutSent([image("b")], sent)).toEqual([]);
  });

  it("tells the app to ask before an exit while an image is read or waits, and no longer after it left", () => {
    const told = vi.fn(), stop = watchUnsaved(told);
    useImageDrafts.setState({ reading: { x: 1 } });
    changeImages("x", () => [{ id: "a", name: "a.png", url: "data:a" }]);
    useImageDrafts.setState({ reading: { x: 0 } });
    expect(told.mock.calls).toEqual([[["image"]]]);
    changeImages("x", () => []);
    expect(told).toHaveBeenLastCalledWith([]);
    stop();
  });

  it("puts sent images back up to the limit, and none when the draft has no room for them", () => {
    const urls = () => useImageDrafts.getState().images["t"]?.map(({ url }) => url);
    changeImages("t", () => [{ id: "a", name: "a.png", url: "data:a" }]);
    expect(reattachImages("t", ["data:1", "data:2", "data:3", "data:4", "data:5"])).toBe(false);
    expect(urls()).toEqual(["data:a"]);
    expect(reattachImages("t", ["data:1"])).toBe(true);
    useImageDrafts.setState({ reading: { t: 2 } });
    expect(reattachImages("t", ["data:2"])).toBe(false);
    expect(reattachImages("t", [])).toBe(true);
    expect(urls()).toEqual(["data:a", "data:1"]);
    expect(reattachImages("empty", ["data:1", "data:2", "data:3", "data:4", "data:5"])).toBe(true);
    expect(useImageDrafts.getState().images["empty"]).toHaveLength(4);
  });
});
