// 입력창의 이미지 첨부이다 (#2838). 붙여넣거나 끌어 놓은 이미지를 data URL 로 바꿔 다음 메시지의 `image` 입력으로
// 보낸다. 첨부는 초안처럼 스레드마다 이 창의 메모리에 있다. 화면을 옮겨도 남고, 앱을 닫으면 없어진다.
import { create } from "zustand";

import { t } from "../../shared/i18n";
import { noteUnsavedText } from "../session/unsavedEdits";

export const MAX_IMAGE_BYTES = 10 * 1024 * 1024;
export const MAX_IMAGES = 4;

export interface ImageAttachment {
  id: string;
  name: string;
  /** `data:image/...;base64,...` 이다. */
  url: string;
}

export interface AttachmentFile {
  name: string;
  type: string;
  size: number;
}

/** 모델이 읽는 이미지 형식이다. SVG 같은 다른 형식은 이미지로 보내면 턴이 실패하므로 여느 파일처럼 다룬다. */
export const IMAGE_TYPES: readonly string[] = ["image/png", "image/jpeg", "image/webp", "image/gif"];

/**
 * 붙여 넣은 것 가운데 첨부할 파일이다. 비어 있으면 글을 넣는다. 표 프로그램은 고른 칸의 글과 그 그림을 함께 준다: 사람이 복사한 것은 글이다.
 * 글이 그 파일의 이름이거나 (macOS 의 Finder) 주소 하나이면 (브라우저의 그림 복사) 사람이 복사한 것은 파일이다. 표의 칸 하나는 끝에 줄바꿈이 있다.
 */
export function pastedFiles(files: readonly File[], text: string): readonly File[] {
  const about = /^[a-z][a-z+.-]*:[\\/].*$/i.test(text) || text.split(/[\r\n]+/).every((line) => !line.trim() || files.some((file) => file.name === line));
  return about ? files : [];
}

/** 첨부할 수 없는 이유이다. 첨부할 수 있으면 null 이다. */
export function refuseAttachment(file: AttachmentFile, attachedCount: number): string | null {
  if (!IMAGE_TYPES.includes(file.type)) return t("conversation.imageTypes", { name: file.name });
  if (file.size > MAX_IMAGE_BYTES) return t("conversation.imageSize", { size: MAX_IMAGE_BYTES / 1024 / 1024, name: file.name });
  if (attachedCount >= MAX_IMAGES) return t("conversation.imageLimit", { count: MAX_IMAGES });
  return null;
}

/** 보낸 첨부만 뺀다. 보내는 동안 새로 붙인 첨부는 남긴다. */
export function withoutSent(current: readonly ImageAttachment[], sent: readonly ImageAttachment[]): ImageAttachment[] {
  const sentIds = new Set(sent.map((image) => image.id));
  return current.filter((image) => !sentIds.has(image.id));
}

// shortcut: 보내지 않은 이미지는 창을 닫을 때까지 메모리에 있다. 여러 스레드에 큰 이미지를 두어 메모리가 문제가 되면 전체 한도를 둔다.
/** `reading` 은 읽는 중인 파일의 수이다. 읽는 중인 파일도 첨부 자리를 차지한다. */
export const useImageDrafts = create<{ images: Record<string, readonly ImageAttachment[]>; reading: Record<string, number> }>(() => ({ images: {}, reading: {} }));

// 앱을 끄면 이미지는 없어진다. 끄기 전에 main 이 묻는다.
useImageDrafts.subscribe(({ images, reading }) =>
  noteUnsavedText("image", Object.values(images).some((each) => each.length > 0) || Object.values(reading).some((count) => count > 0)));

export function changeImages(key: string, change: (current: readonly ImageAttachment[]) => readonly ImageAttachment[]): void {
  useImageDrafts.setState(({ images }) => ({ images: { ...images, [key]: change(images[key] ?? []) } }));
}

/** 전에 보낸 이미지를 앞에서부터 한도까지 `key` 의 초안에 다시 붙인다. 초안에 자리가 모자라면 하나도 붙이지 않고 false 이다. */
export function reattachImages(key: string, urls: readonly string[]): boolean {
  const { images, reading } = useImageDrafts.getState();
  const added = urls.slice(0, MAX_IMAGES).map((url) => ({ id: crypto.randomUUID(), name: t("conversation.imageSentBefore"), url }));
  if (added.length === 0) return true;
  if (added.length + (images[key]?.length ?? 0) + (reading[key] ?? 0) > MAX_IMAGES) return false;
  changeImages(key, (current) => [...current, ...added]);
  return true;
}

/** 붙였거나 읽는 중인 이미지가 있다. */
export function hasImages(key: string): boolean {
  const { images, reading } = useImageDrafts.getState();
  return (images[key]?.length ?? 0) + (reading[key] ?? 0) > 0;
}

/** 읽는 중인 이미지가 모두 붙을 때까지 기다린다. */
export function imagesRead(key: string): Promise<void> {
  const busy = () => (useImageDrafts.getState().reading[key] ?? 0) > 0;
  return new Promise((resolve) => {
    if (!busy()) return resolve();
    const stop = useImageDrafts.subscribe(() => {
      if (busy()) return;
      stop();
      resolve();
    });
  });
}

/** 이미지를 읽어 `key` 의 초안에 붙인다. 읽는 동안 다른 스레드로 옮겨도 고른 스레드에 붙는다. */
export function attachImages(key: string, files: readonly File[], refuse: (why: string) => void): void {
  const reading = (change: number) => useImageDrafts.setState((state) => ({ reading: { ...state.reading, [key]: (state.reading[key] ?? 0) + change } }));
  for (const file of files) {
    const state = useImageDrafts.getState();
    const refused = refuseAttachment(file, (state.images[key]?.length ?? 0) + (state.reading[key] ?? 0));
    if (refused) {
      refuse(refused);
      continue;
    }
    reading(1);
    readImage(file).then(
      (image) => changeImages(key, (current) => [...current, image]),
      (cause: unknown) => refuse(cause instanceof Error ? cause.message : String(cause)),
    ).finally(() => reading(-1));
  }
}

/** 파일을 data URL 로 읽는다. */
function readImage(file: File): Promise<ImageAttachment> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error(t("conversation.imageUnreadable", { name: file.name })));
    reader.onload = () => resolve({ id: `${Date.now()}-${Math.random().toString(16).slice(2)}`, name: file.name || t("conversation.imagePasted"), url: String(reader.result) });
    reader.readAsDataURL(file);
  });
}
