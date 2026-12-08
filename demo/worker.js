// The reader of the demo runs here, so loading a model and reading a long text do not block the page. A message
// {id, lang, text, k} loads the model of lang once and answers {id, words} with read(text, k), or words null when text
// is left out. A failed load answers {id, error} and is tried again on the next message.

import { G2P } from "./tinyg2p/index.js";

const readers = new Map();

onmessage = async ({ data: { id, lang, text, k } }) => {
  if (!readers.has(lang)) readers.set(lang, G2P.load(lang));
  try {
    const g2p = await readers.get(lang);
    postMessage({ id, words: text === undefined ? null : g2p.read(text, k) });
  } catch (e) {
    readers.delete(lang);
    postMessage({ id, error: String(e) });
  }
};
