// The browser entry: the WebAssembly module and a model are fetched on first use, a model is gunzipped with
// DecompressionStream. node.js reuses the class with the files read from disk.

import init, { Model } from "./pkg/tinyg2p_wasm.js";
// The URL of each model, made by build.sh from the model files.
import MODELS from "./models.js";

/** The largest k of read, MAX_K in src/lib.rs. */
export const MAX_K = 100;

export const LANGUAGES = Object.keys(MODELS);

// The glue in pkg/ checks no types: a number traps the WebAssembly module and an object with a length leaks its
// memory.
function string(text) {
  if (typeof text !== "string") {
    throw new TypeError(`text must be a string, got ${typeof text}`);
  }
  return text;
}

/** A reader of one language around a WebAssembly Model, made with load or fromBytes. */
export class G2P {
  #model;

  constructor(model) {
    this.#model = model;
  }

  /** The bytes at url. node.js reads them from disk. */
  static async bytes(url) {
    const response = await fetch(url);
    if (!response.ok) {
      throw new Error(`could not fetch ${url}: ${response.status}`);
    }
    return response.arrayBuffer();
  }

  /** A reader of the model in bytes, gzipped or not. */
  static async fromBytes(bytes) {
    if (!(bytes instanceof ArrayBuffer || bytes instanceof Uint8Array)) {
      throw new TypeError("the model must be an ArrayBuffer or a Uint8Array");
    }
    // The URL is written here, not left to the glue in pkg/, so a bundler that merges the glue into its bundle finds
    // the module too.
    await init({ module_or_path: new URL("./pkg/tinyg2p_wasm_bg.wasm", import.meta.url) });
    let b = new Uint8Array(bytes);
    if (b[0] === 0x1f && b[1] === 0x8b) {
      const stream = new Blob([b]).stream().pipeThrough(new DecompressionStream("gzip"));
      try {
        b = new Uint8Array(await new Response(stream).arrayBuffer());
      } catch (cause) {
        throw new Error("the gzipped model is cut off or damaged", { cause });
      }
    }
    return new this(new Model(b));
  }

  /** The reader of the shipped model of lang, with the model of its foreign words (index.d.ts). */
  static async load(lang, options = {}) {
    // hasOwn, so a name that every object inherits (toString) is an unknown language too.
    const url = options.url ?? (Object.hasOwn(MODELS, lang) ? MODELS[lang]() : undefined);
    if (!url) {
      throw new Error(`unknown language ${JSON.stringify(lang)}, expected one of ${LANGUAGES.join(", ")}`);
    }
    const g = await this.fromBytes(await this.bytes(url));
    const tag = g.#model.foreign();
    if (tag) {
      // The model of other stays with g after other is freed.
      const other = await this.load(tag);
      g.#model.readForeign(other.#model);
      other.free();
    }
    return g;
  }

  read(text, k = 1) {
    if (typeof k !== "number") {
      throw new TypeError(`k must be a number, got ${typeof k}`);
    }
    return JSON.parse(this.#live().read(string(text), k));
  }

  ipa(text) {
    return this.#live().ipa(string(text));
  }

  free() {
    this.#model?.free();
    this.#model = null;
  }

  #live() {
    if (!this.#model) throw new Error("this G2P was freed");
    return this.#model;
  }
}
