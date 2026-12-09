import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type ChatImage, chatImageName, decodeChatImages } from "../delegation/chatImages";

/** Files this process wrote for a running send. The page may upload only these (CDP `DOM.setFileInputFiles`). */
const allowed = new Set<string>();

export function uploadAllowed(files: unknown): boolean {
  return Array.isArray(files) && files.length > 0 && files.every((file) => typeof file === "string" && allowed.has(file));
}

/** Writes a send's images to a new private folder. `dispose` deletes them and withdraws the upload permission. */
export async function writeChatUploads(images: readonly ChatImage[]) {
  const decoded = decodeChatImages(images);
  if (!decoded) throw new Error("chat_request_invalid");
  const directory = await mkdtemp(join(tmpdir(), "akra-chat-upload-"));
  const files: { path: string; mimeType: ChatImage["mimeType"] }[] = [];
  const dispose = async () => {
    for (const file of files) allowed.delete(file.path);
    await rm(directory, { recursive: true, force: true });
  };
  try {
    for (const [index, image] of decoded.entries()) {
      const file = join(directory, chatImageName(index, image));
      await writeFile(file, image.bytes, { mode: 0o600, flag: "wx" });
      files.push({ path: file, mimeType: image.mimeType });
      allowed.add(file);
    }
  } catch (error) {
    await dispose();
    throw error;
  }
  return { files, dispose };
}
