// Build the values entry point from immutable Git objects, then compare isolated engines.
"use strict";
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const {execFileSync} = require("node:child_process");
const {parseArgs} = require("node:util");

const {values} = parseArgs({options: {
  repo: {type: "string", default: "."}, base: {type: "string"}, candidate: {type: "string"},
  node: {type: "string", multiple: true}, jsc: {type: "string", multiple: true},
  "check-only": {type: "boolean"}, "plain-only": {type: "boolean"}, interleaved: {type: "boolean"}, time: {type: "boolean"}, output: {type: "string"},
}});
if (!values.base || !values.candidate || (values.time && values["check-only"])) {
  throw new Error("Supply --base REV --candidate REV and optionally --time or --check-only.");
}
const repo = path.resolve(values.repo);
const project = path.join("npm-packages", "convex");
const esbuild = require(require.resolve("esbuild", {paths: [path.join(repo, project)]}));
const worker = fs.readFileSync(path.join(__dirname, "workloads.js"), "utf8");
const engines = [
  ...(values.node || (values.jsc ? [] : [process.execPath])).map(file => ({kind: "node", file})),
  ...(values.jsc || []).map(file => ({kind: "jsc", file})),
];
const temp = fs.mkdtempSync(path.join(os.tmpdir(), "convex-values-replay-"));

function execute(file, args, options = {}) {
  return execFileSync(file, args, {encoding: "utf8", maxBuffer: 128 * 1024 * 1024, ...options});
}
function commit(rev) {
  return execute("git", ["rev-parse", "--verify", rev + "^{commit}"], {cwd: repo}).trim();
}

function bundle(rev, dest) {
  fs.mkdirSync(dest);
  const source = execute("git", ["archive", rev, project + "/src", project + "/package.json"],
                         {cwd: repo, encoding: null});
  execute("tar", ["-xf", "-", "-C", dest], {input: source});
  const build = esbuild.buildSync({
    absWorkingDir: dest, entryPoints: [project + "/src/values/index.ts"],
    bundle: true, write: false, format: "iife", globalName: "Sdk", platform: "neutral", target: "es2022",
  });
  return build.outputFiles[0].text;
}

function makeVectors() {
  let rng = 0x633a241;
  function next() {
    rng = (Math.imul(rng, 1664525) + 1013904223) >>> 0;
    return rng;
  }
  // The generator seed differs from the timed traces. Generate full expected
  // strings in Node so the JavaScriptCore check uses the same independent oracle.
  const sizes = [...Array.from({length: 257}, (_, i) => i),
                 511, 512, 513, 1023, 1024, 1025,
                 16382, 16383, 16384, 16385, 32765, 32766, 32767, 65535, 65536, 65537];
  for (let i = 0; i < 200; i++) sizes.push(next() % 2000);
  const vectors = [];
  for (const n of sizes) {
    for (const offset of [0, 1, 13]) {
      const seed = next();
      let state = seed;
      const storage = Buffer.alloc(n + offset + 7);
      for (let i = 0; i < storage.length; i++) {
        state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
        storage[i] = state >>> 24;
      }
      vectors.push([n, offset, seed, storage.subarray(offset, n + offset).toString("base64")]);
    }
  }
  return vectors;
}

function writeWorkers(label, source, vectors) {
  const paths = {};
  for (const mode of ["check", "fallback", "measure", "encodePlain", "roundtripPlain", "interleaved100"]) {
    const diagnostic = mode === "encodePlain" || mode === "roundtripPlain" || mode === "interleaved100";
    const filename = path.join(temp, label + "-" + mode + ".js");
    const fallback = mode === "fallback" ? "delete Uint8Array.prototype.toBase64;\n" : "";
    const config = mode === "measure" || diagnostic ? {mode} : {mode: "check", vectors};
    const extraWorker = mode === "interleaved100" ? "interleaved.js" : "plain-controls.js";
    const workload = diagnostic ? fs.readFileSync(path.join(__dirname, extraWorker), "utf8") : worker;
    fs.writeFileSync(filename, fallback + "const config = " + JSON.stringify(config) + ";\n" + source + "\n" + workload);
    paths[mode] = filename;
  }
  return paths;
}

function run(engine, script) {
  return JSON.parse(execute(engine.file, [script]));
}
function median(numbers) {
  const xs = numbers.toSorted ? numbers.toSorted((a,b) => a-b) : [...numbers].sort((a,b) => a-b);
  const mid = Math.floor(xs.length / 2);
  return xs.length % 2 ? xs[mid] : (xs[mid-1] + xs[mid]) / 2;
}

function check(engine, files) {
  const summary = {};
  for (const mode of ["check", "fallback"]) {
    const a = run(engine, files.baseline[mode]);
    const b = run(engine, files.candidate[mode]);
    if (JSON.stringify(a) !== JSON.stringify(b) || (mode === "fallback" && b.nativeAvailable)) {
      throw new Error("Engine correctness check counts differ or native API was not disabled.");
    }
    summary[mode] = b;
  }
  return summary;
}

function timings(engine, files, mode = "measure") {
  // Each process loads exactly one SDK. Across a cycle, each implementation
  // occupies each position twice. A2 runs the identical baseline independently.
  const orders = ["ABC", "BCA", "CAB", "ACB", "CBA", "BAC"];
  const scripts = {A: files.baseline[mode], B: files.candidate[mode], C: files.baseline[mode]};
  const samples = [];
  for (let i = 0; i < 12; i++) {
    const order = orders[i % orders.length];
    const sample = {};
    for (const label of order) sample[label] = run(engine, scripts[label]);
    for (const name of Object.keys(sample.A)) {
      for (const label of ["B", "C"]) {
        if (sample.A[name].witness !== sample[label][name].witness ||
            sample.A[name].iterations !== sample[label][name].iterations) {
          throw new Error("Unequal timing witnesses: " + name);
        }
      }
    }
    samples.push({order, ...sample});
  }
  const summaries = {};
  for (const name of Object.keys(samples[0].A)) {
    const ratios = samples.map(s => s.A[name].durationNs / s.B[name].durationNs);
    const aa = samples.map(s => s.A[name].durationNs / s.C[name].durationNs);
    const perOp = label => median(samples.map(s => s[label][name].durationNs / s[label][name].iterations));
    const interval = xs => {const sorted = [...xs].sort((a,b) => a-b); return [sorted[2], sorted[9]];};
    summaries[name] = {speedupInterval: interval(ratios), aaInterval: interval(aa), baselineNsPerOperation: perOp("A"), candidateNsPerOperation: perOp("B"),
                       speedup: median(ratios), baselineVsBaseline: median(aa)};
  }
  return {summaries, samples};
}

function main() {
  const report = {base: commit(values.base), candidate: commit(values.candidate), engines: []};
  const vectors = makeVectors();
  const files = {};
  for (const [label, rev] of [["baseline", report.base], ["candidate", report.candidate]]) {
    const source = bundle(rev, path.join(temp, label));
    files[label] = writeWorkers(label, source, vectors);
  }
  // Check all requested engines before any timings.
  for (const engine of engines) {
    const name = engine.kind === "node" ? "Node " + execute(engine.file, ["--version"]).trim()
                                       : "JavaScriptCore (" + os.platform() + " " + os.release() + ")";
    report.engines.push({name, checks: check(engine, files)});
    console.error(name + " correctness passed");
  }
  if (values.time) {
    for (const [i, engine] of engines.entries()) {
      if (values["plain-only"]) {
        report.engines[i].isolated = {};
        for (const mode of ["encodePlain", "roundtripPlain"]) {
          report.engines[i].isolated[mode] = timings(engine, files, mode);
          console.error(report.engines[i].name + " " + mode + " isolated control complete");
          if (values.output) fs.writeFileSync(values.output, JSON.stringify(report, null, 2) + "\n");
        }
      } else if (values.interleaved) {
        report.engines[i].interleaved = timings(engine, files, "interleaved100");
      } else report.engines[i].timings = timings(engine, files);
      console.error(report.engines[i].name + " timing complete");
      if (values.output) fs.writeFileSync(values.output, JSON.stringify(report, null, 2) + "\n");
    }
  }
  const output = JSON.stringify(report, null, 2) + "\n";
  if (values.output) fs.writeFileSync(values.output, output);
  else process.stdout.write(output);
}

try { main(); } finally { fs.rmSync(temp, {recursive: true, force: true}); }
