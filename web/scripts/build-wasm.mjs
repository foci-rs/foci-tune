// Builds foci-tune-wasm and generates its JavaScript bindings into src/wasm.
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync } from "node:fs";
import path from "node:path";

const TARGET = "wasm32-unknown-unknown";
const web = path.resolve(import.meta.dirname, "..");
const root = path.resolve(web, "..");

function run(command, args, options = {}) {
  const result = spawnSync(command, args, { cwd: root, stdio: "inherit", ...options });
  if (result.error !== undefined) {
    console.error(`build:wasm: cannot run ${command}: ${result.error.message}`);
    if (command === "wasm-bindgen" && result.error.code === "ENOENT") {
      console.error(`Install the CLI: ${installLine(lockedBindgenVersion())}`);
    }
    process.exit(1);
  }
  if (result.status !== 0) {
    console.error(`build:wasm: ${command} ${args.join(" ")} failed`);
    process.exit(result.status ?? 1);
  }
  return result.stdout?.toString() ?? "";
}

const capture = (command, args) => run(command, args, { stdio: ["ignore", "pipe", "inherit"] });

const installLine = (version) => `cargo install wasm-bindgen-cli --version ${version} --locked`;

function lockedBindgenVersion() {
  const lock = readFileSync(path.join(root, "Cargo.lock"), "utf8");
  const found = /\[\[package\]\]\nname = "wasm-bindgen"\nversion = "([^"]+)"/.exec(lock);
  if (found === null) {
    console.error("build:wasm: Cargo.lock has no wasm-bindgen package");
    process.exit(1);
  }
  return found[1];
}

const locked = lockedBindgenVersion();
const installed = capture("wasm-bindgen", ["--version"]).trim().split(/\s+/)[1];
if (installed !== locked) {
  console.error(
    `build:wasm: wasm-bindgen-cli ${installed} is installed, but Cargo.lock pins wasm-bindgen ${locked}.\n` +
      `Install the matching CLI: ${installLine(locked)}`,
  );
  process.exit(1);
}

if (!capture("rustup", ["target", "list", "--installed"]).split("\n").includes(TARGET)) {
  run("rustup", ["target", "add", TARGET]);
}

// The outer `cargo build` holds the lock on target/ while build.rs runs this script.
const targetDir = path.join(root, "target", "wasm");
run("cargo", [
  "build",
  "-p",
  "foci-tune-wasm",
  "--release",
  "--target",
  TARGET,
  "--target-dir",
  targetDir,
  // wasm-bindgen reads the enabled wasm features from a section that stripping removes.
  "--config",
  "profile.release.strip=false",
]);
// Bindings are staged and only changed files copied, so an unchanged module keeps its timestamps
// and does not make build.rs (which watches src/) rerun on the next cargo build.
const staged = path.join(targetDir, "bindgen");
run("wasm-bindgen", [
  "--target",
  "web",
  "--out-dir",
  staged,
  "--out-name",
  "index",
  path.join(targetDir, TARGET, "release", "foci_tune_wasm.wasm"),
]);
const out = path.join(web, "src", "wasm");
mkdirSync(out, { recursive: true });
for (const name of readdirSync(staged)) {
  const from = path.join(staged, name);
  const to = path.join(out, name);
  if (!existsSync(to) || !readFileSync(from).equals(readFileSync(to))) copyFileSync(from, to);
}
