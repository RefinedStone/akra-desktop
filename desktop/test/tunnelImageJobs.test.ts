import { createHash } from "node:crypto";
import { mkdir, mkdtemp, realpath, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { listTunnelImages, previewTunnelImage } from "../src/main/tunnelImageJobs";

vi.mock("node:fs/promises", async (original) => {
  const fs = await original<typeof import("node:fs/promises")>();
  return { ...fs, realpath: vi.fn(fs.realpath) };
});

const id = "a".repeat(32);
const bytes = Buffer.from("cached image fixture");
const receipt = {
  protocol: "AKRA_BROWSER_IMAGE_V1", jobId: id, requestId: "release-card", state: "completed",
  updatedAt: "2026-12-03T11:01:00Z", downloadValidated: true,
  result: { extension: ".png", mimeType: "image/png", sha256: createHash("sha256").update(bytes).digest("hex") },
};
let home: string;
let dir: string;
beforeEach(async () => {
  home = await mkdtemp(join(tmpdir(), "akra-image-jobs-"));
  dir = join(home, "jobs", id);
  await mkdir(dir, { recursive: true });
});
afterEach(async () => { vi.mocked(realpath).mockReset(); await rm(home, { recursive: true, force: true }); });

it("refuses a redirected jobs directory", async () => {
  const redirected = join(home, "redirected");
  await mkdir(redirected);
  await symlink(join(home, "jobs"), join(redirected, "jobs"), "junction");
  await expect(listTunnelImages(redirected)).rejects.toThrow();
});

it("drops a record when its canonical location changes between lookup and descriptor validation", async () => {
  await writeFile(join(dir, "job.json"), JSON.stringify(receipt));
  const fs = await vi.importActual<typeof import("node:fs/promises")>("node:fs/promises");
  let checks = 0;
  vi.mocked(realpath).mockImplementation(async path => {
    const canonical = await fs.realpath(path);
    if (path === join(dir, "job.json") && ++checks === 2) return join(home, "moved");
    return canonical;
  });
  expect(await listTunnelImages(home)).toEqual({ jobs: [], skipped: 1 });
});

it("lists persisted jobs without exposing instructions or output paths", async () => {
  await writeFile(join(dir, "job.json"), JSON.stringify({ ...receipt, savedPath: "private", request: { prompt: "private" } }));
  expect(await listTunnelImages(home)).toEqual({ skipped: 0, jobs: [{
    id, requestId: receipt.requestId, state: "completed", updatedAt: "2026-12-03T11:01:00.000Z", hasPreview: true,
  }] });
  await writeFile(join(dir, "result.png"), bytes);
  expect(await previewTunnelImage(home, id)).toBe("data:image/png;base64," + bytes.toString("base64"));
  await writeFile(join(dir, "result.png"), "replaced");
  await expect(previewTunnelImage(home, id)).rejects.toThrow();
});

it("separates missing, malformed and mismatched records from available results", async () => {
  expect(await listTunnelImages(join(home, "missing"))).toEqual({ jobs: [], skipped: 0 });
  await writeFile(join(dir, "job.json"), JSON.stringify({ ...receipt, jobId: "other" }));
  expect(await listTunnelImages(home)).toEqual({ jobs: [], skipped: 1 });
  await expect(previewTunnelImage(home, "../")).rejects.toThrow();
  await writeFile(join(dir, "job.json"), JSON.stringify({ ...receipt, downloadValidated: false }));
  expect((await listTunnelImages(home)).jobs[0]?.hasPreview).toBe(false);
  await expect(previewTunnelImage(home, id)).rejects.toThrow();
});
