/** One word of a text read by G2P.read. start and end are UTF-16 offsets into the text, as JavaScript counts them. */
export interface Word {
  start: number;
  end: number;
  /** The reading in context, the one G2P.ipa gives. */
  ipa: string;
  /** The reading, one item per sound. ˈ is an item of its own, and so is the space between the words of a number. */
  phones: string[];
  /**
   * The probability of ipa under the model, 1 when no model chose (an exception entry, letter names, a number, a rule)
   * and always in zh-CN, yue and ja-JP, which give no alternatives. Not an accuracy estimate.
   */
  p: number;
  /** At most k - 1 other readings, most probable first, each with no alternatives. */
  alternatives: Word[];
}

import type { Language } from "./models.js";
export type { Language };

/** The language tags of the shipped models. */
export declare const LANGUAGES: readonly Language[];

/** The largest k of G2P.read. */
export declare const MAX_K: number;

/** A reader of one language. */
export declare class G2P {
  private constructor();
  /**
   * The reader of the shipped model of lang, with the shipped models that read its foreign words (Latin words in
   * Mandarin text). In the browser the model is fetched (from options.url if given), in Node it is read from disk
   * (options.url is then a path or a URL object).
   */
  static load(lang: Language, options?: { url?: string | URL }): Promise<G2P>;
  /** A reader of a model file, gzipped or not. Its foreign words stay as written. */
  static fromBytes(bytes: Uint8Array | ArrayBuffer): Promise<G2P>;
  /**
   * The words of text with their readings, each with at most k - 1 alternatives. k is an integer from 1 to MAX_K, else
   * RangeError. A text that is no string is a TypeError. The cache keeps the readings of one
   * k, so keep one k per reader.
   */
  read(text: string, k?: number): Word[];
  /** text with each word and number replaced by its IPA reading in context. A lone surrogate comes back as U+FFFD. */
  ipa(text: string): string;
  /** Free the WebAssembly memory of the model and its cache. After it, read and ipa throw, and free does nothing. */
  free(): void;
}
