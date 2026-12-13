// Size experiment only. Synthetic single-writer payloads and ephemeral keys.
// This does not implement the Heddly protocol or model forwarding receipts.
import { strict as assert } from 'node:assert';
import { createCipheriv, createDecipheriv, generateKeyPairSync, randomBytes, sign, verify } from 'node:crypto';
import { readFileSync } from 'node:fs';

const { privateKey, publicKey } = generateKeyPairSync('ed25519');
const key = randomBytes(32);
const library = randomBytes(16);
const writer = randomBytes(16);

function measure(size, start, end) {
  const routing = Buffer.alloc(54);
  routing[0] = 1;
  library.copy(routing, 1);
  writer.copy(routing, 17);
  routing.writeUInt32BE(1, 33); // generation
  routing[37] = 0; // bucket
  routing.writeBigUInt64BE(BigInt(start), 38);
  routing.writeBigUInt64BE(BigInt(end), 46);
  const data = Buffer.concat([routing, Buffer.alloc(size)]);
  const signed = Buffer.concat([data, sign(null, data, privateKey)]);
  const nonce = randomBytes(12);
  const seal = createCipheriv('aes-256-gcm', key, nonce);
  const wire = Buffer.concat([nonce, seal.update(signed), seal.final(), seal.getAuthTag()]);
  const open = createDecipheriv('aes-256-gcm', key, wire.subarray(0, 12));
  open.setAuthTag(wire.subarray(-16));
  const clear = Buffer.concat([open.update(wire.subarray(12, -16)), open.final()]);
  assert.deepEqual(clear.subarray(0, -64), data);
  assert(verify(null, data, publicKey, clear.subarray(-64)));
  assert.equal(wire.length, size + 146);
  return wire.length;
}

console.log('mode,engine,iteration,routine_bytes,routine_wrapped,reconnect7,reconnect30,reconnect90,reconnect180');
for (const row of JSON.parse(readFileSync(process.argv[2], 'utf8')).rows) {
  let raw = 0, wrapped = 0, seq = 0;
  for (const {bytes, edits} of row.batches) {
    raw += bytes;
    wrapped += measure(bytes, seq + 1, seq + edits);
    seq += edits;
  }
  assert.equal(seq, 4680);
  const offline = [7, 30, 90, 180].map(lag =>
    measure(row.reconnect.find(x => x.lag === lag).bytes, seq - lag * 26 + 1, seq));
  console.log([row.mode, row.engine, row.iteration, raw, wrapped, ...offline].join(','));
}
