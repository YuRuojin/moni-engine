const fs = require("fs");
const path = require("path");
const { spawn, spawnSync } = require("child_process");

// The soak gate always runs the release build: stability numbers from a debug
// build say nothing about release behavior.
const build = spawnSync("cargo", ["build", "--release"], { stdio: "inherit" });
if (build.error) throw build.error;
if (build.status !== 0) throw new Error(`cargo build --release exited with ${build.status}`);

const executable = process.env.MONI_BIN || path.join("target", "release", `moni${process.platform === "win32" ? ".exe" : ""}`);
const frames = Number(process.env.MONI_SOAK_FRAMES || "1200");
// Memory sampling requires Windows; MONI_SOAK_MEMORY=0 turns it off
// explicitly, which must fail the gate so a soak without samples is never a
// silent pass.
const memorySampling = process.env.MONI_SOAK_MEMORY !== "0";
const child = spawn(executable, ["editor", "--frames", String(frames)], {
  stdio: ["ignore", "pipe", "pipe"],
});
let output = "";
let errors = "";
const memory = [];
const started = Date.now();
child.stdout.on("data", chunk => output += chunk);
child.stderr.on("data", chunk => errors += chunk);

function sampleMemory() {
  if (!memorySampling || process.platform !== "win32" || !child.pid || child.exitCode !== null) return;
  const result = spawnSync("powershell.exe", [
    "-NoProfile",
    "-Command",
    `(Get-Process -Id ${child.pid}).WorkingSet64`,
  ], { encoding: "utf8", timeout: 1500 });
  const bytes = Number(result.stdout.trim());
  if (Number.isFinite(bytes) && bytes > 0) memory.push({ elapsedMs: Date.now() - started, bytes });
}
const timer = setInterval(sampleMemory, 250);
child.on("close", status => {
  clearInterval(timer);
  sampleMemory();
  const steady = memory.slice(3);
  const minimum = steady.length ? Math.min(...steady.map(sample => sample.bytes)) : 0;
  const last = memory.length ? memory[memory.length - 1].bytes : 0;
  const growthBytes = minimum && last ? last - minimum : 0;
  const growthPercent = minimum ? growthBytes / minimum * 100 : 0;
  const report = {
    // Every condition is mandatory: the exit code, enough memory samples,
    // and both growth bounds must hold, so missing data fails the gate.
    ok: status === 0 && memory.length >= 4 && growthBytes <= 16 * 1024 * 1024 && growthPercent <= 25,
    frames,
    status,
    durationMs: Date.now() - started,
    memorySampling,
    memorySupported: memory.length > 0,
    samples: memory.length,
    minWorkingSetBytes: minimum,
    lastWorkingSetBytes: last,
    growthBytes,
    growthPercent,
    stdout: output.trim(),
    stderr: errors.trim(),
  };
  fs.mkdirSync(path.join("target", "testing"), { recursive: true });
  fs.writeFileSync(path.join("target", "testing", "soak-report.json"), JSON.stringify(report, null, 2) + "\n");
  console.log(JSON.stringify({ ok: report.ok, report: "target/testing/soak-report.json", memorySupported: report.memorySupported, growthPercent }));
  if (!report.ok) process.exitCode = 1;
});
