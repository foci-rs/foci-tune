import { readFileSync } from "node:fs";
import path from "node:path";
import { initSync } from "./wasm";

initSync({ module: readFileSync(path.join(import.meta.dirname, "wasm", "index_bg.wasm")) });
