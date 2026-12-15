// Argon2id for the web wallet's key file, off the page's thread (64 MiB and 3 passes take a few seconds, longer on a
// phone). It gets the password's bytes and the file's settings, answers the 32-byte key, and keeps nothing: the
// page starts one worker per key file and ends it after the answer.
import { argon2id } from './vendor/@noble/hashes/argon2.js';

self.onmessage = (e) => {
  const { pw, salt, m, t, p } = e.data || {};
  try {
    const key = argon2id(pw, salt, { m, t, p, dkLen: 32 });
    self.postMessage({ key }, [key.buffer]);
  } catch (err) {
    self.postMessage({ error: String((err && err.message) || err) });
  } finally {
    if (pw && pw.fill) pw.fill(0);
  }
};
