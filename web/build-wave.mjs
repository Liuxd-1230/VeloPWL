import { execFileSync } from "node:child_process";
import { mkdirSync, copyFileSync } from "node:fs";
import { join } from "node:path";

const target = "wasm32-unknown-unknown";
const args = ["build", "--release", "-p", "velopwl-wave", "--target", target];
execFileSync("cargo", args, { stdio: "inherit" });
const { target_directory } = JSON.parse(execFileSync("cargo", ["metadata", "--format-version", "1", "--no-deps"], { encoding: "utf8" }));
mkdirSync("public", { recursive: true });
copyFileSync(join(target_directory, target, "release", "velopwl_wave.wasm"), "public/wave.wasm");
