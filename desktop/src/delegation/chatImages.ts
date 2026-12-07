import { createHash } from "node:crypto";

/** One image for a delegated ChatGPT send. `data` is base64; the Gateway decides nothing else about it. */
export interface ChatImage {
  mimeType: ChatImageType;
  data: string;
}
export type ChatImageType = "image/png" | "image/jpeg" | "image/webp" | "image/gif";

export const MAX_CHAT_IMAGES = 10;
export const MAX_CHAT_IMAGE_BYTES = 20 * 1024 * 1024;
/** All images of one send together. A queued send keeps them in memory until it starts. */
export const MAX_CHAT_IMAGES_TOTAL_BYTES = 50 * 1024 * 1024;
const EXTENSIONS: Record<ChatImageType, string> = { "image/png": ".png", "image/jpeg": ".jpg", "image/webp": ".webp", "image/gif": ".gif" };
const BASE64 = /^[A-Za-z0-9+/]+={0,2}$/;

function signatureMatches(type: ChatImageType, bytes: Buffer): boolean {
  if (type === "image/png") return bytes.subarray(0, 8).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]));
  if (type === "image/jpeg") return bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff;
  if (type === "image/gif") return /^GIF8[79]a$/.test(bytes.subarray(0, 6).toString("latin1"));
  return bytes.subarray(0, 4).toString("latin1") === "RIFF" && bytes.subarray(8, 12).toString("latin1") === "WEBP";
}

/**
 * Checks a send's images and decodes them: at most 10, each at most 20 MiB and 50 MiB together, a known
 * image type whose bytes start with that type's signature. `undefined` means the list is invalid.
 */
export function decodeChatImages(value: unknown): { mimeType: ChatImageType; bytes: Buffer }[] | undefined {
  if (!Array.isArray(value) || value.length === 0 || value.length > MAX_CHAT_IMAGES) return undefined;
  const images: { mimeType: ChatImageType; bytes: Buffer }[] = [];
  let total = 0;
  for (const entry of value) {
    const { mimeType, data } = entry ?? {};
    if (typeof mimeType !== "string" || !Object.hasOwn(EXTENSIONS, mimeType) || typeof data !== "string"
      || data.length > Math.ceil(MAX_CHAT_IMAGE_BYTES / 3) * 4 || !BASE64.test(data)) return undefined;
    const bytes = Buffer.from(data, "base64");
    total += bytes.length;
    if (bytes.length === 0 || bytes.length > MAX_CHAT_IMAGE_BYTES || total > MAX_CHAT_IMAGES_TOTAL_BYTES
      || !signatureMatches(mimeType as ChatImageType, bytes)) return undefined;
    images.push({ mimeType: mimeType as ChatImageType, bytes });
  }
  return images;
}

/**
 * The file name ChatGPT shows for an image. It follows the content and position only, so the same send
 * gets the same names again (the core fingerprints them).
 */
export function chatImageName(index: number, image: { mimeType: ChatImageType; bytes: Buffer }): string {
  const hash = createHash("sha256").update(image.bytes).digest("hex").slice(0, 12);
  return `akra-image-${index + 1}-${hash}${EXTENSIONS[image.mimeType]}`;
}
