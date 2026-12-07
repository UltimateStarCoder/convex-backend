"use strict";

// Run one public operation per fresh process. No binary fixtures or other
// workloads are prepared here, so they cannot affect tiering or allocations.
const inputs = Array.from({length: 16}, (_, i) => ({
  sequence: i + 4105, room: "room-" + i, tags: ["open", "v3", "feed"], active: (i % 2) === 1,
  meta: {message: "held-out document " + i, value: 127.25}, stamp: 1_720_807_004_582 + 11 * i,
}));
function encode(i) {
  return Sdk.convexToJson(inputs[i & 15]).meta.message.charCodeAt(0);
}
function roundtrip(i) {
  const wire = JSON.stringify(Sdk.convexToJson(inputs[i & 15]));
  return Sdk.jsonToConvex(JSON.parse(wire)).sequence;
}
const justEncode = config.mode === "encodePlain";
const operation = justEncode ? encode : roundtrip;
const iterations = justEncode ? 220000 : 85000;
const warmStart = performance.now();
let warmCalls = 0;
let warmWitness = 0;
do {
  for (let i = 0; i < 64; i++) warmWitness += operation(warmCalls++);
} while (performance.now() - warmStart < 150);
const start = performance.now();
let witness = 0;
for (let i = 0; i < iterations; i++) witness = (witness + operation(i)) | 0;
const durationNs = (performance.now() - start) * 1e6;
if (!Number.isFinite(warmWitness) || !(durationNs > 0)) throw new Error("Invalid plain control");
const result = {[config.mode]: {iterations, durationNs, witness}};
if (typeof print === "function") print(JSON.stringify(result));
else console.log(JSON.stringify(result));
