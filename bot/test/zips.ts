import { crc32, deflateRawSync } from "node:zlib";

export interface Entry {
  name: string;
  data: Uint8Array | string;
  stored?: boolean;
  declaredSize?: number;
}

// Sizes live only in the central directory, as with a streamed upload.
export function zip(entries: Entry[], counted = entries.length): Uint8Array {
  const locals: Buffer[] = [];
  const central: Buffer[] = [];
  let offset = 0;
  for (const { name, data, stored, declaredSize } of entries) {
    const raw = Buffer.from(data);
    const body = stored ? raw : deflateRawSync(raw);
    const path = Buffer.from(name);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(0x08, 6);
    local.writeUInt16LE(stored ? 0 : 8, 8);
    local.writeUInt16LE(path.length, 26);
    const descriptor = Buffer.alloc(16);
    descriptor.writeUInt32LE(0x08074b50, 0);
    descriptor.writeUInt32LE(crc32(raw), 4);
    descriptor.writeUInt32LE(body.length, 8);
    descriptor.writeUInt32LE(raw.length, 12);
    const header = Buffer.alloc(46);
    header.writeUInt32LE(0x02014b50, 0);
    header.writeUInt16LE(0x08, 8);
    header.writeUInt16LE(stored ? 0 : 8, 10);
    header.writeUInt32LE(body.length, 20);
    header.writeUInt32LE(declaredSize ?? raw.length, 24);
    header.writeUInt16LE(path.length, 28);
    header.writeUInt32LE(offset, 42);
    locals.push(local, path, body, descriptor);
    central.push(header, path);
    offset += 30 + path.length + body.length + 16;
  }
  const directory = Buffer.concat(central);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(counted, 8);
  end.writeUInt16LE(counted, 10);
  end.writeUInt32LE(directory.length, 12);
  end.writeUInt32LE(offset, 16);
  return new Uint8Array(Buffer.concat([...locals, directory, end]));
}
