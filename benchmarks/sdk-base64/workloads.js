// The replay script loads one complete SDK bundle and the configuration before this file.
"use strict";

function bytes(length, offset, seed) {
  const storage = new Uint8Array(length + offset + 7);
  let state = seed;
  for (let i = 0; i < storage.length; i++) {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    storage[i] = state >>> 24;
  }
  return storage.subarray(offset, offset + length);
}

function ensure(condition, context) {
  if (!condition) throw new Error(context);
}

function sameBytes(actual, expected, context) {
  ensure(actual.length === expected.length, context + " length");
  for (let i = 0; i < actual.length; i++) {
    ensure(actual[i] === expected[i], context + " byte " + i);
  }
}

function urlSafe(standard) {
  return standard.replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function check(vectors) {
  let bufferChecks = 0;
  for (let i = 0; i < vectors.length; i++) {
    const [n, offset, seed, expected] = vectors[i];
    const input = bytes(n, offset, seed);
    ensure(Sdk.Base64.fromByteArray(input) === expected, "Base64 " + i);
    ensure(Sdk.Base64.fromByteArrayUrlSafeNoPadding(input) === urlSafe(expected), "URL-safe " + i);
    const buffer = input.slice().buffer;
    const encoded = Sdk.convexToJson({ body: buffer, label: "test" });
    ensure(encoded.body.$bytes === expected, "encoded document " + i);
    const decoded = Sdk.jsonToConvex(JSON.parse(JSON.stringify(encoded)));
    sameBytes(new Uint8Array(decoded.body), input, "decoded document " + i);
    if (typeof Buffer === "function") {
      const nodeBuffer = Buffer.from(input.buffer, input.byteOffset, input.byteLength);
      ensure(Sdk.Base64.fromByteArray(nodeBuffer) === expected, "Node Buffer " + i);
      bufferChecks++;
    }
  }
  const alphabet = new Uint8Array([251,255,255,251,255,255,251,255,255]);
  ensure(Sdk.Base64.fromByteArray(alphabet) === "+///+///+///", "standard alphabet");
  ensure(Sdk.Base64.fromByteArrayUrlSafeNoPadding(alphabet) === "-___-___-___", "URL alphabet");
  alphabet.toBase64 = () => "overridden";
  ensure(Sdk.Base64.fromByteArray(alphabet) === "+///+///+///", "instance method override");
  const asArray = Array.from(alphabet);
  const forwardingProxy = new Proxy(alphabet, {
    get(target, key) { return Reflect.get(target, key, target); },
  });
  const alternateViews = [asArray, new Uint8ClampedArray(asArray), new Uint16Array(asArray),
                          Object.assign({length: asArray.length}, asArray), forwardingProxy];
  for (const input of alternateViews) {
    ensure(Sdk.Base64.fromByteArray(input) === "+///+///+///", "array-like compatibility");
  }
  let crossRealmChecks = 0;
  if (typeof require === "function" && typeof process !== "undefined") {
    const foreign = require("node:vm").runInNewContext("new Uint8Array([251,255,255,251,255,255,251,255,255])");
    ensure(Sdk.Base64.fromByteArray(foreign) === "+///+///+///", "cross-realm view");
    crossRealmChecks++;
  }
  let resizableChecks = 0;
  if (typeof ArrayBuffer.prototype.resize === "function") {
    const storage = new ArrayBuffer(16, {maxByteLength: 24});
    const fixed = new Uint8Array(storage, 8, 8);
    fixed[0] = 255;
    storage.resize(7);
    ensure(Sdk.Base64.fromByteArray(fixed) === "", "out-of-bounds resized view");
    storage.resize(16);
    ensure(Sdk.Base64.fromByteArray(fixed) === "AAAAAAAAAAA=", "restored resized view");
    resizableChecks++;
  }
  let sharedChecks = 0;
  if (typeof SharedArrayBuffer === "function") {
    const storage = new SharedArrayBuffer(11);
    const shared = new Uint8Array(storage, 1, 9);
    shared.set(alphabet);
    ensure(Sdk.Base64.fromByteArray(shared) === "+///+///+///", "shared buffer view");
    sharedChecks++;
  }
  let detachedChecks = 0;
  if (typeof ArrayBuffer.prototype.transfer === "function" || typeof structuredClone === "function") {
    const view = new Uint8Array(8);
    const buffer = view.buffer;
    if (typeof buffer.transfer === "function") buffer.transfer();
    else structuredClone(buffer, {transfer: [buffer]});
    ensure(Sdk.Base64.fromByteArray(view) === "", "detached view");
    ensure(Sdk.Base64.fromByteArrayUrlSafeNoPadding(view) === "", "detached URL-safe view");
    let error;
    try { Sdk.convexToJson(buffer); } catch (e) { error = e; }
    ensure(error instanceof TypeError, "detached ArrayBuffer serialization");
    detachedChecks++;
  }
  for (const [value, expected] of [
    [0n, "AAAAAAAAAAA="], [1n, "AQAAAAAAAAA="], [-1n, "//////////8="],
    [(1n << 63n) - 1n, "/////////38="], [-(1n << 63n), "AAAAAAAAAIA="],
    [0x12345678n, "eFY0EgAAAAA="],
  ]) {
    const encoded = Sdk.convexToJson(value);
    ensure(encoded.$integer === expected, "integer " + value);
    ensure(Sdk.jsonToConvex(encoded) === value, "integer round trip");
  }
  for (const [value, expected] of [
    [-0, "AAAAAAAAAIA="], [Infinity, "AAAAAAAA8H8="], [-Infinity, "AAAAAAAA8P8="],
    [NaN, "AAAAAAAA+H8="],
  ]) {
    const encoded = Sdk.convexToJson(value);
    ensure(encoded.$float === expected, "float encoding " + value);
    ensure(Object.is(Sdk.jsonToConvex(encoded), value), "float round trip");
  }
  return {binaryVectors: vectors.length, nodeBufferChecks: bufferChecks, detachedChecks,
          crossRealmChecks, resizableChecks, sharedChecks, arrayLikeChecks: alternateViews.length, numericVectors: 10, nativeAvailable: typeof Uint8Array.prototype.toBase64 === "function"};
}

const scenarios = [
  ["binary1", 65_000],
  ["binary2", 65_000],
  ["binary3", 65_000],
  ["binary4", 65_000],
  ["binary7", 65_000],
  ["binary8", 65_000],
  ["binary64", 24_000],
  ["binary1024", 2500],
  ["binary65536", 64],
  ["integer8", 55_000],
  ["roundtrip4096", 600],
  ["encodePlain", 17_000],
  ["roundtripPlain", 6000],
];

function fixtures() {
  const kinds = {};
  for (const n of [1, 2, 3, 4, 7, 8, 64, 1024, 65536]) {
    const pool = Array.from({length: 16}, (_, i) => bytes(n, i % 5, 0xd3e1b07 + i * 307).slice().buffer);
    kinds["binary" + n] = (i) => {
      const s = Sdk.convexToJson(pool[i & 15]).$bytes;
      return s.charCodeAt(s.length - 2);
    };
  }
  const ints = Array.from({length:16}, (_, i) => 0x474ddd1805041234n + BigInt(i));
  kinds.integer8 = (i) => Sdk.convexToJson(ints[i & 15]).$integer.charCodeAt(2);
  const plain = Array.from({length: 16}, (_, i) => ({
    sequence: i + 4105, room: "room-" + i, tags: ["open", "v3", "feed"], active: (i % 2) === 1,
    meta: {message: "held-out document " + i, value: 127.25}, stamp: 1_720_807_004_582 + 11 * i,
  }));
  const withBinary = plain.map((doc, i) => ({
    ...doc, payload: bytes(4096, i % 7, 0x2c9de11 + 237 * i).slice().buffer,
  }));
  function roundtrip(value) {
    return Sdk.jsonToConvex(JSON.parse(JSON.stringify(Sdk.convexToJson(value))));
  }
  kinds.roundtrip4096 = (i) => {
    const result = roundtrip(withBinary[i & 15]);
    return new Uint8Array(result.payload)[i & 4095] + result.sequence;
  };
  kinds.encodePlain = (i) => Sdk.convexToJson(plain[i & 15]).meta.message.charCodeAt(0);
  kinds.roundtripPlain = (i) => roundtrip(plain[i & 15]).sequence;
  return kinds;
}

function measure() {
  const kinds = fixtures();
  const timings = {};
  for (const [name, iterations] of scenarios) {
    const fn = kinds[name];
    let warmCalls = 0;
    let sink = 0;
    const warmStart = performance.now();
    do {
      for (let i = 0; i < 32; i++) sink += fn(warmCalls++);
    } while (performance.now() - warmStart < 18);
    const start = performance.now();
    let witness = 0;
    for (let i = 0; i < iterations; i++) witness = (witness + fn(i)) | 0;
    const durationNs = (performance.now() - start) * 1e6;
    ensure(Number.isFinite(sink) && durationNs > 0, "timing " + name);
    timings[name] = {iterations, durationNs, witness};
  }
  return timings;
}

const result = config.mode === "check" ? check(config.vectors) : measure();
if (typeof print === "function") print(JSON.stringify(result));
else console.log(JSON.stringify(result));
