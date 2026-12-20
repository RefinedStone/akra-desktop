import { createHash } from "node:crypto";

export function cyclonedxSerialNumber(namespace, sourceSha, sha256) {
  // RFC 9562 UUIDv8 leaves the remaining bits available for a SHA-256-based name.
  const id = createHash("sha256").update(`${namespace}\0`).update(sourceSha).update(sha256).digest();
  id[6] = (id[6] & 0x0f) | 0x80;
  id[8] = (id[8] & 0x3f) | 0x80;
  const hex = id.toString("hex", 0, 16);
  return `urn:uuid:${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}
