// The reader of the demo runs here, so loading a model and reading a long text do not block the page. A message
// {id, lang, text, k} loads the model of lang once and answers {id, words, ipa} with read(text, k) and ipa(text), or
// words null when text is left out. A failed load answers {id, error} and is tried again on the next message.

import { G2P } from "./tinyg2p/index.js";

const readers = new Map();

onmessage = async ({ data: { id, lang, text, k } }) => {
  if (!readers.has(lang)) readers.set(lang, G2P.load(lang));
  try {
    const g2p = await readers.get(lang);
    postMessage(text === undefined ? { id, words: null } : { id, words: g2p.read(text, k), ipa: g2p.ipa(text) });
  } catch (e) {
    readers.delete(lang);
    postMessage({ id, error: String(e) });
  }
};
