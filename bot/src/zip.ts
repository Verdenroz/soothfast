import { Refusal } from "./replies.ts";

const END = 0x06054b50;
const CENTRAL = 0x02014b50;
const LOCAL = 0x04034b50;
const END_SIZE = 22;
const CENTRAL_SIZE = 46;
const LOCAL_SIZE = 30;
const COMMENT_MAX = 0xffff;

/** The stream's bytes, or `undefined` once it passes `max`. */
export async function readCapped(
  stream: ReadableStream<Uint8Array>,
  max: number,
): Promise<Uint8Array | undefined> {
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let length = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    length += value.length;
    if (length > max) {
      await reader.cancel();
      return undefined;
    }
    chunks.push(value);
  }
  const out = new Uint8Array(length);
  chunks.reduce((offset, chunk) => {
    out.set(chunk, offset);
    return offset + chunk.length;
  }, 0);
  return out;
}

const broken = () => new Refusal("The artifact is not a zip the bot can read.");

function endRecord(view: DataView): number {
  const last = view.byteLength - END_SIZE;
  for (let at = last; at >= Math.max(0, last - COMMENT_MAX); at--)
    if (view.getUint32(at, true) === END) return at;
  throw broken();
}

// Sizes come from the central directory: a streamed entry's own header
// leaves them zero.
function locate(bytes: Uint8Array, name: string) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const end = endRecord(view);
  const count = view.getUint16(end + 10, true);
  const at = view.getUint32(end + 16, true);
  const only = new Refusal(`The artifact must hold only ${name}.`);
  if (count !== 1) throw only;
  if (at + CENTRAL_SIZE > end || view.getUint32(at, true) !== CENTRAL)
    throw broken();
  const nameLength = view.getUint16(at + 28, true);
  const length =
    CENTRAL_SIZE +
    nameLength +
    view.getUint16(at + 30, true) +
    view.getUint16(at + 32, true);
  const found = bytes.subarray(
    at + CENTRAL_SIZE,
    at + CENTRAL_SIZE + nameLength,
  );
  if (at + length !== end || new TextDecoder().decode(found) !== name)
    throw only;
  const local = view.getUint32(at + 42, true);
  if (local + LOCAL_SIZE > at || view.getUint32(local, true) !== LOCAL)
    throw broken();
  const start =
    local +
    LOCAL_SIZE +
    view.getUint16(local + 26, true) +
    view.getUint16(local + 28, true);
  const size = view.getUint32(at + 20, true);
  if (start + size > at) throw broken();
  return {
    method: view.getUint16(at + 10, true),
    data: bytes.subarray(start, start + size),
  };
}

async function inflate(data: Uint8Array, max: number) {
  const stream = new Blob([data])
    .stream()
    .pipeThrough(new DecompressionStream("deflate-raw"));
  return readCapped(stream, max).catch(() => {
    throw broken();
  });
}

/** The content of a zip that holds exactly one file, `name`. */
export async function readOnlyEntry(
  bytes: Uint8Array,
  name: string,
  max: number,
): Promise<Uint8Array> {
  const { method, data } = locate(bytes, name);
  if (method !== 0 && method !== 8) throw broken();
  const content =
    method === 8
      ? await inflate(data, max)
      : data.length <= max
        ? data
        : undefined;
  if (!content) throw new Refusal(`${name} is too large.`);
  return content;
}
