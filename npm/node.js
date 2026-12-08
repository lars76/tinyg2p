// The Node entry: the class of index.js with the WebAssembly module read from disk at import, a model read with
// readFile (options.url may be a path).

import { readFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { initSync } from "./pkg/tinyg2p_wasm.js";
import { G2P as Browser, LANGUAGES, MAX_K } from "./index.js";

export { LANGUAGES, MAX_K };

initSync({ module: readFileSync(new URL("./pkg/tinyg2p_wasm_bg.wasm", import.meta.url)) });

export class G2P extends Browser {
  static bytes(url) {
    return readFile(url);
  }
}
