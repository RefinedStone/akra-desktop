import { open } from "node:fs/promises";
import { basename } from "node:path";

const peMachine = { x64: 0x8664, arm64: 0xaa64 };
const machCpu = { x64: 0x01000007, arm64: 0x0100000c };
const mach64Magic = 0xfeedfacf;
const machExecutable = 2;

async function readHeader(file, size, position = 0) {
  const header = Buffer.alloc(size);
  const { bytesRead } = await file.read(header, 0, size, position);
  return bytesRead === size ? header : null;
}

async function matchesWindows(file, architecture) {
  const dos = await readHeader(file, 64);
  if (!dos || dos.readUInt16LE(0) !== 0x5a4d) return false;
  const offset = dos.readUInt32LE(60);
  if (offset < dos.length) return false;
  const pe = await readHeader(file, 26, offset);
  if (!pe || pe.readUInt32LE(0) !== 0x00004550) return false;
  const characteristics = pe.readUInt16LE(22);
  return pe.readUInt16LE(4) === peMachine[architecture]
    && (characteristics & 0x2002) === 0x0002 // executable image, not a DLL
    && pe.readUInt16LE(20) >= 2 && pe.readUInt16LE(24) === 0x020b;
}

function matchesMachHeader(header, cpu) {
  return header?.readUInt32LE(0) === mach64Magic && header.readUInt32LE(4) === cpu
    && header.readUInt32LE(12) === machExecutable;
}

async function matchesMac(file, architecture) {
  const header = await readHeader(file, 32);
  if (!header) return false;
  const cpu = machCpu[architecture];
  if (matchesMachHeader(header, cpu)) return true;
  const magic = header.readUInt32BE(0);
  if (magic !== 0xcafebabe && magic !== 0xcafebabf) return false;

  // Apple universal files store their slice table in big-endian order.
  const wide = magic === 0xcafebabf;
  const stride = wide ? 32 : 20;
  const count = header.readUInt32BE(4);
  const tableEnd = 8 + count * stride;
  const { size } = await file.stat();
  if (tableEnd > size) return false;
  for (let index = 0; index < count; index += 1) {
    const slice = await readHeader(file, stride, 8 + index * stride);
    if (!slice || slice.readUInt32BE(0) !== cpu) continue;
    const start = wide ? Number(slice.readBigUInt64BE(8)) : slice.readUInt32BE(8);
    const length = wide ? Number(slice.readBigUInt64BE(16)) : slice.readUInt32BE(12);
    if (start < tableEnd || length < 32 || start > size - length) continue;
    if (matchesMachHeader(await readHeader(file, 32, start), cpu)) return true;
  }
  return false;
}

export async function checkGatewayBinary(path, platform, architecture) {
  const file = await open(path, "r");
  try {
    const matches = platform === "win32" ? await matchesWindows(file, architecture) : await matchesMac(file, architecture);
    if (!matches) throw new Error(`Expected ${basename(path)} to be an executable for ${platform}-${architecture}`);
  } finally {
    await file.close();
  }
}
