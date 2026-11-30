// Display-free subset of testing/plugin-compat.cjs for CI runners without a
// windowing system or GPU. Cases excluded here (permission denial, golden
// rendering) require a winit event loop / windowed runtime and stay a local
// `npm run test:compat` gate.
const fs = require("fs");
const path = require("path");
const { spawnSync } = require("child_process");

const executable = path.join("target", "debug", `moni${process.platform === "win32" ? ".exe" : ""}`);
const results = [];

function run(args, expectedStatus = 0) {
  const result = spawnSync(executable, args, {
    encoding: "utf8",
    maxBuffer: 16 * 1024 * 1024,
    timeout: 60000,
  });
  if (result.error) throw result.error;
  if (result.status !== expectedStatus) {
    throw new Error(`${args.join(" ")} exited with ${result.status}, expected ${expectedStatus}\n${result.stdout}\n${result.stderr}`);
  }
  return `${result.stdout}\n${result.stderr}`;
}

function json(args) {
  return JSON.parse(run(args));
}

function verify(name, fn) {
  fn();
  results.push({ name, ok: true });
}

fs.mkdirSync(path.join("target", "testing"), { recursive: true });

verify("capabilities-and-static-api", () => {
  const capabilities = json(["capabilities"]);
  if (capabilities.profiles.pluginApiVersion !== 1 || capabilities.host.maxSystemTasks !== 1024 || capabilities.world.assets.queueCapacity !== 64 || !capabilities.components["core.model"]) {
    throw new Error("capability contract mismatch");
  }
});

verify("profile-dependency-order", () => {
  const profile = json(["profile", "dump", "--profile", "default"]);
  const ids = profile.plugins.map(plugin => plugin.manifest.id);
  if (ids.join(",") !== "core.fbx,core.render,core.scripting,core.simulation") throw new Error("unexpected default profile");
});

verify("headless-and-minimal", () => {
  for (const profile of ["headless", "minimal"]) {
    const result = json(["headless", "--profile", profile]);
    if (result.gpuInitialized || result.quickjsInitialized || result.fbxLoaded) throw new Error(`${profile} initialized a forbidden provider`);
  }
});

verify("scene-v2-roundtrip", () => {
  const output = path.join("target", "testing", "compat-roundtrip.mnsc");
  json(["scene", "testing/assets/benchmark-3d.mnsc", "--output", output, "--name", "compat"]);
  const scene = JSON.parse(fs.readFileSync(output, "utf8"));
  if (scene.version !== 2 || !scene.entities[0].components["core.model"]) throw new Error("scene migration failed");
});

verify("corrupt-input-isolation", () => {
  // Synthetic binary-FBX header keeps the case self-contained; the
  // local suite additionally truncates a real FBX when provided.
  const fixtures = [
    Buffer.alloc(0),
    Buffer.from("not an fbx file"),
    Buffer.concat([
      Buffer.from("Kaydara FBX Binary  \0\x1a\0", "latin1"),
      Buffer.from([0x28, 0x00, 0x00, 0x00]), // version 7400
      Buffer.alloc(160, 0x41),
    ]),
  ];
  fixtures.forEach((contents, index) => {
    const input = path.join("target", "testing", `corrupt-${index}.fbx`);
    const output = path.join("target", "testing", `corrupt-${index}.mnec`);
    fs.writeFileSync(input, contents);
    run(["cook", input, "--output", output, "--isolate"], 1);
    if (fs.existsSync(output)) throw new Error("corrupt input produced an output package");
  });
});

verify("structured-fuzz-smoke", () => {
  const report = json(["fuzz", "--iterations", "400", "--seed", "7"]);
  const outcomes = report.outcomes || {};
  if (report.panics && report.panics.length > 0) throw new Error("fuzzer caught parser panics");
  if (!outcomes.ok && !outcomes.rejected) throw new Error("fuzzer produced no outcomes");
});

console.log(JSON.stringify({ ok: true, results }, null, 2));
