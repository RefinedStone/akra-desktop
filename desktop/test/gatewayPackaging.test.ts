import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test } from "vitest";

// @ts-expect-error -- plain ESM packaging script without type declarations
import { checkGatewayBinary } from "../packaging/gateway-binary.mjs";

function pe(machine: number, characteristics = 0x0002): Buffer {
  const header = Buffer.alloc(64 + 24 + 240);
  header.write("MZ");
  header.writeUInt32LE(64, 60);
  header.write("PE\0\0", 64);
  header.writeUInt16LE(machine, 68);
  header.writeUInt16LE(240, 84);
  header.writeUInt16LE(characteristics, 86);
  header.writeUInt16LE(0x020b, 88);
  return header;
}

function mach(cpu: number, fileType = 2): Buffer {
  const header = Buffer.alloc(32);
  header.writeUInt32LE(0xfeedfacf);
  header.writeUInt32LE(cpu, 4);
  header.writeUInt32LE(fileType, 12);
  return header;
}

function universal(slice: Buffer, offset = 28): Buffer {
  const table = Buffer.alloc(28);
  table.writeUInt32BE(0xcafebabe);
  table.writeUInt32BE(1, 4);
  table.writeUInt32BE(0x0100000c, 8);
  table.writeUInt32BE(offset, 16);
  table.writeUInt32BE(slice.length, 20);
  return Buffer.concat([table, slice]);
}

function universal64(slice: Buffer): Buffer {
  const table = Buffer.alloc(40);
  table.writeUInt32BE(0xcafebabf);
  table.writeUInt32BE(1, 4);
  table.writeUInt32BE(0x01000007, 8);
  table.writeBigUInt64BE(40n, 16);
  table.writeBigUInt64BE(BigInt(slice.length), 24);
  return Buffer.concat([table, slice]);
}

test.each([
  { label: "Windows x64 PE", binary: pe(0x8664), platform: "win32", arch: "x64", accept: true },
  { label: "Windows arm64 PE", binary: pe(0xaa64), platform: "win32", arch: "arm64", accept: true },
  { label: "wrong Windows architecture", binary: pe(0x8664), platform: "win32", arch: "arm64", accept: false },
  { label: "Windows DLL", binary: pe(0x8664, 0x2002), platform: "win32", arch: "x64", accept: false },
  { label: "thin Mac x64", binary: mach(0x01000007), platform: "darwin", arch: "x64", accept: true },
  { label: "thin Mac arm64", binary: mach(0x0100000c), platform: "darwin", arch: "arm64", accept: true },
  { label: "Mac universal slice", binary: universal(mach(0x0100000c)), platform: "darwin", arch: "arm64", accept: true },
  { label: "Mac wide universal table", binary: universal64(mach(0x01000007)), platform: "darwin", arch: "x64", accept: true },
  { label: "wrong Mac slice", binary: universal(mach(0x01000007)), platform: "darwin", arch: "arm64", accept: false },
  { label: "truncated Mac slice", binary: universal(mach(0x0100000c), 29), platform: "darwin", arch: "arm64", accept: false },
  { label: "Mac dylib", binary: mach(0x0100000c, 6), platform: "darwin", arch: "arm64", accept: false },
  { label: "other platform", binary: pe(0xaa64), platform: "darwin", arch: "arm64", accept: false },
  { label: "text file", binary: Buffer.from("invalid gateway"), platform: "win32", arch: "x64", accept: false },
])("checks $label before packaging", async ({ binary, platform, arch, accept }) => {
  const directory = await mkdtemp(join(tmpdir(), "akra-gateway-header-"));
  try {
    const path = join(directory, "gateway");
    await writeFile(path, binary);
    const result = checkGatewayBinary(path, platform, arch);
    if (accept) await expect(result).resolves.toBeUndefined();
    else await expect(result).rejects.toThrow(`Expected gateway to be an executable for ${platform}-${arch}`);
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
});
