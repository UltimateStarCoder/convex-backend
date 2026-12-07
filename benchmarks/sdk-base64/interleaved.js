"use strict";

// Fixed trace: 100 ordinary document encodes followed by a fully consumed
// 4 KiB binary document round trip. Input setup happens before warmup/timing.
const plain = Array.from({length: 16}, (_, i) => ({
  sequence: i + 4105, room: "room-" + i, tags: ["open", "v3", "feed"], active: (i % 2) === 1,
  meta: {message: "held-out document " + i, value: 127.25}, stamp: 1_720_807_004_582 + 11 * i,
}));
const binary = plain.map((item, n) => {
  const bytes = new Uint8Array(4096);
  let state = 0xa080d527 + n * 237;
  for (let i = 0; i < bytes.length; i++) {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    bytes[i] = state >>> 24;
  }
  return {...item, payload: bytes.buffer};
});
function group(n) {
  let checksum = 0;
  for (let i = 0; i < 100; i++) {
    checksum += Sdk.convexToJson(plain[(n + i) & 15]).meta.message.charCodeAt(0);
  }
  const encoded = Sdk.convexToJson(binary[n & 15]);
  const result = Sdk.jsonToConvex(JSON.parse(JSON.stringify(encoded)));
  return checksum + result.sequence + new Uint8Array(result.payload)[n & 4095];
}
const warmStart = performance.now();
let warmGroups = 0;
let warmWitness = 0;
do { warmWitness += group(warmGroups++); } while (performance.now() - warmStart < 150);
const iterations = 1200;
let witness = 0;
const start = performance.now();
for (let i = 0; i < iterations; i++) witness = (witness + group(i)) | 0;
const durationNs = (performance.now() - start) * 1e6;
if (!Number.isFinite(warmWitness) || !(durationNs > 0)) throw new Error("Invalid interleaved workload");
const result = {interleaved100: {iterations, durationNs, witness}};
if (typeof print === "function") print(JSON.stringify(result));
else console.log(JSON.stringify(result));
