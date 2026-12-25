// Media fixtures for the live probes: a WAV and an MP4, both written from bytes, with no
// encoder anywhere. Two probes need the same sound (webview-range-probe.js and
// playback-autoplay-probe.js), and a second copy of a container writer is how a fixture starts
// lying about its own tables.
//
// This file is that block moved out of webview-range-probe.js, not rewritten: the bytes each
// builder produces are checked against the ones the shipping probe produced before the move
// (docs/TESTING.md, #108's item), so "moved, not retyped" is a measurement rather than a claim.

const RATE = 8000;

// ---------- the fixture: a WAV written from bytes, no encoder involved ----------
function wavBytes(seconds) {
  const DATA_BYTES = seconds * RATE * 2;
  const head = Buffer.alloc(44);
  head.write('RIFF', 0);
  head.writeUInt32LE(36 + DATA_BYTES, 4);
  head.write('WAVE', 8);
  head.write('fmt ', 12);
  head.writeUInt32LE(16, 16);
  head.writeUInt16LE(1, 20); // PCM
  head.writeUInt16LE(1, 22); // mono
  head.writeUInt32LE(RATE, 24);
  head.writeUInt32LE(RATE * 2, 28);
  head.writeUInt16LE(2, 32);
  head.writeUInt16LE(16, 34);
  head.write('data', 36);
  head.writeUInt32LE(DATA_BYTES, 40);
  const body = Buffer.alloc(DATA_BYTES);
  for (let n = 0; n < DATA_BYTES / 2; n += 1) {
    const t = n / RATE;
    const click = n % (RATE * 10) < 200 ? 0.35 : 0;
    const v = 0.25 * Math.sin(2 * Math.PI * 220 * t) + click;
    body.writeInt16LE(Math.round(Math.max(-1, Math.min(1, v)) * 32767), n * 2);
  }
  return Buffer.concat([head, body]);
}

// ---------- the #79 app fixture: the same waveform as PCM audio in an MP4 ----------
// The app-case bytes have to *sniff* as video to reach the #79 play path, and `sniff_media`
// reads an `ftyp` box as video/mp4. This webview decodes uncompressed audio inside an MP4, so
// a video row that plays needs no encoder anywhere: measured in the app's own webview, `twos`,
// `sowt` and `raw ` report the full duration and seek, while `ipcm`, and PCM in WebM, MKV and
// AVI, answer MEDIA_ERR_SRC_NOT_SUPPORTED.
//
// Hand-written boxes, every one fixed-size: ftyp, a moov whose tables are single-entry (one
// sample description, one time delta, one chunk, one sample size), then mdat. `stco` counts
// from the front of the file, so the table is built with a placeholder, the moov is measured,
// and one rebuild settles the number - sizes cannot shift because nothing here is variable.
// `moov` in front is what lets a player seek from a window that starts at 0.
const be32 = (v) => Buffer.from([(v >>> 24) & 0xff, (v >>> 16) & 0xff, (v >>> 8) & 0xff, v & 0xff]);
const be16 = (v) => Buffer.from([(v >>> 8) & 0xff, v & 0xff]);
const box = (type, payload) => Buffer.concat([be32(8 + payload.length), Buffer.from(type, 'ascii'), payload]);
const fullBits = (version, flags) => be32(((version & 0xff) << 24) | (flags & 0xffffff));
const fullBox = (type, version, flags, rest) => box(type, Buffer.concat([fullBits(version, flags), rest]));
/** 3x3 identity: 16.16 on the diagonal, 2.30 in the last row. */
const MATRIX = Buffer.from([
  0, 0, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0x10, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0x40, 0, 0, 0, 0, 0,
]);

/** The same 220 Hz hum with a click every ten seconds, as 16-bit samples. */
function pcmSamples(seconds, littleEndian) {
  const out = Buffer.alloc(seconds * RATE * 2);
  for (let n = 0; n < seconds * RATE; n += 1) {
    const t = n / RATE;
    const click = n % (RATE * 10) < 200 ? 0.35 : 0;
    const v = 0.25 * Math.sin(2 * Math.PI * 220 * t) + click;
    const s = Math.round(Math.max(-1, Math.min(1, v)) * 32767);
    if (littleEndian) out.writeInt16LE(s, n * 2);
    else out.writeInt16BE(s, n * 2);
  }
  return out;
}

/** `sowt` is little-endian PCM, so the sound is the same samples the WAV fixture carries. */
function mp4Bytes(seconds) {
  const samples = seconds * RATE;
  const ftyp = box('ftyp', Buffer.concat([
    Buffer.from('isom', 'ascii'), be32(0), Buffer.from('isomiso2mp41', 'ascii'),
  ]));
  const mvhd = fullBox('mvhd', 0, 0, Buffer.concat([
    be32(0), be32(0), be32(1000), be32(seconds * 1000),
    Buffer.from([0, 0x01, 0, 0]), // 1.0 playback rate
    Buffer.from([0x01, 0x00]), // full volume
    Buffer.alloc(10), MATRIX, Buffer.alloc(24), be32(2),
  ]));
  const tkhd = fullBox('tkhd', 0, 3, Buffer.concat([
    be32(0), be32(0), be32(1), be32(0), be32(seconds * 1000), be32(0), be32(0),
    be16(0), be16(0), be16(0x0100), be16(0), MATRIX, be32(0), be32(0),
  ]));
  const mdhd = fullBox('mdhd', 0, 0, Buffer.concat([
    be32(0), be32(0), be32(RATE), be32(samples), Buffer.from([0x55, 0xe4, 0, 0]), // 'und'
  ]));
  const hdlr = fullBox('hdlr', 0, 0, Buffer.concat([
    be32(0), Buffer.from('soun', 'ascii'), Buffer.alloc(12), Buffer.from('SoundHandler\0', 'ascii'),
  ]));
  const smhd = fullBox('smhd', 0, 0, Buffer.alloc(4));
  const dref = box('dref', Buffer.concat([fullBits(0, 0), be32(1), box('url ', fullBits(0, 1))]));
  const entry = box('sowt', Buffer.concat([
    Buffer.alloc(6), be16(1), // reserved, data reference index
    be16(0), be16(0), be32(0), // version, revision, reserved
    be16(1), be16(16), be16(0), be16(0), // channels, bits, pre-defined, reserved
    be16(RATE), be16(0), // sample rate as 16.16 fixed point
  ]));
  const stsd = box('stsd', Buffer.concat([fullBits(0, 0), be32(1), entry]));
  const stts = fullBox('stts', 0, 0, Buffer.concat([be32(1), be32(samples), be32(1)]));
  const stsc = fullBox('stsc', 0, 0, Buffer.concat([be32(1), be32(1), be32(samples), be32(1)]));
  const stsz = fullBox('stsz', 0, 0, Buffer.concat([be32(2), be32(samples)]));
  const tables = (stco) => box('moov', Buffer.concat([mvhd, box('trak', Buffer.concat([
    tkhd, box('mdia', Buffer.concat([mdhd, hdlr, box('minf', Buffer.concat([
      smhd, box('dinf', dref), box('stbl', Buffer.concat([stsd, stts, stsc, stsz, stco])),
    ]))])),
  ]))]));
  const withOffset = (off) => tables(fullBox('stco', 0, 0, Buffer.concat([be32(1), be32(off)])));
  const moov = withOffset(0);
  const final = withOffset(ftyp.length + moov.length + 8);
  return Buffer.concat([ftyp, final, box('mdat', pcmSamples(seconds, true))]);
}

/** A fixture whose own numbers lie proves nothing about the app, so its tree is walked here
 *  and a bad one stops the run instead of turning into a mysterious player error: `stco` has
 *  to land on an `mdat` header, `stsz` has to describe the samples that are really there, and
 *  every box size has to be paid for. */
function mp4Tree(buf, seconds) {
  const notes = [];
  let at = 0;
  let mdatAt = -1;
  let stcoAt = -1;
  let stszAt = -1;
  const find = (p, end) => {
    while (p + 8 <= end) {
      const size = buf.readUInt32BE(p);
      const type = buf.toString('ascii', p + 4, p + 8);
      if (size < 8 || p + size > buf.length) {
        notes.push(`${type} at ${p} claims ${size} bytes inside a ${buf.length}-byte file`);
        return;
      }
      if (type === 'mdat') mdatAt = p;
      if (type === 'stco') stcoAt = p;
      if (type === 'stsz') stszAt = p;
      if (['moov', 'trak', 'mdia', 'minf', 'stbl', 'dinf'].includes(type)) find(p + 8, p + size);
      else if (type === 'stsd') find(p + 16, p + size);
      p += size;
    }
  };
  while (at + 8 <= buf.length) {
    const size = buf.readUInt32BE(at);
    const type = buf.toString('ascii', at + 4, at + 8);
    if (size < 8 || at + size > buf.length) {
      notes.push(`top-level ${type} at ${at} claims ${size} of ${buf.length} bytes`);
      break;
    }
    if (type === 'mdat') mdatAt = at;
    if (type === 'moov') find(at + 8, at + size);
    at += size;
  }
  if (at !== buf.length) notes.push(`the box walk ends at ${at}, not at the ${buf.length}-byte end`);
  if (mdatAt < 0) notes.push('no mdat box');
  if (stcoAt < 0) notes.push('no stco box');
  else {
    const off = buf.readUInt32BE(stcoAt + 16);
    // A chunk offset names the first byte of chunk *data*, so the mdat header is the eight
    // bytes in front of it - pointing at the header itself is the mistake this catches.
    const atMdat = buf.toString('ascii', off - 4, off);
    if (atMdat !== 'mdat') notes.push(`stco points into "${atMdat}" at ${off}, not just past an mdat header`);
    else if (buf.readUInt32BE(off - 8) !== buf.length - off + 8)
      notes.push(`mdat declares ${buf.readUInt32BE(off - 8)} bytes, the file leaves ${buf.length - off + 8}`);
  }
  if (stszAt >= 0) {
    const each = buf.readUInt32BE(stszAt + 12);
    const count = buf.readUInt32BE(stszAt + 16);
    if (each !== 2 || count !== seconds * RATE) notes.push(`stsz says ${count} samples of ${each} bytes, not ${seconds * RATE} of 2`);
  }
  return notes;
}

module.exports = { RATE, pcmSamples, wavBytes, mp4Bytes, mp4Tree };
