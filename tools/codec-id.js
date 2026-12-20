// What codec does a video container declare? Read out of the file's own header bytes.
//
//   node tools\codec-id.js <file> [<file> …]
//
// This exists because #74 needed a codec name that was not a guess from a file extension,
// and the app's own tile path never reads one: `videothumb::first_frame` asks the Shell's
// thumbnail provider for a bitmap and gets a bitmap or nothing, so a matrix row can only
// report the **container** the app sniffed. The codec column in `docs\TESTING.md` item 56
// comes from here instead — the Matroska `CodecID` string, or the MP4 sample-entry fourcc —
// which is a fact about the file rather than about its name.
//
// What this does not measure, and will not print: whether any decoder on this machine can
// play the file (that is what the tile matrix measures, separately), and whether a declared
// codec matches the actual bitstream. A container can declare a codec and hold anything.
//
// Read-only: nothing is written, moved or deleted. A file that cannot be read is named and
// costs the run its exit code; it never prints a guess.
//
// Exit code: 0 every file answered, 1 at least one file could not be read, 4 refused (no
// file named, so nothing was measured).

const fs = require("node:fs");

// Codec identifiers the containers in this library actually use, taken from the two
// container specs rather than invented: Matroska writes a `CodecID` string, ISO-BMFF names
// the sample entry with a fourcc.
const MATROSKA = [
  "V_MPEG4/ISO/AVC",
  "V_MPEGH/ISO/HEVC",
  "V_VP8",
  "V_VP9",
  "V_AV1",
  "V_THEORA",
  "V_MS/VFW/FOURCC",
  "A_AAC",
  "A_VORBIS",
  "A_OPUS",
  "A_MPEG/L3",
];
const MP4 = ["avc1", "hvc1", "hev1", "vp08", "vp09", "av01", "mp4v"];

const WINDOW = 4 * 1024 * 1024; // header bytes to scan; both identifiers sit near the front

function container(buf) {
  if (buf.subarray(0, 4).equals(Buffer.from([0x1a, 0x45, 0xdf, 0xa3]))) return "matroska/webm";
  if (buf.subarray(4, 8).toString("latin1") === "ftyp") return "iso-bmff (mp4/mov)";
  if (buf.subarray(0, 4).toString("latin1") === "RIFF") return "riff (avi/wav)";
  if (buf.subarray(0, 2).equals(Buffer.from([0xff, 0xd8]))) return "jpeg";
  return "unknown";
}

function declared(buf, kind) {
  const win = buf.subarray(0, Math.min(WINDOW, buf.length)).toString("latin1");
  if (kind === "matroska/webm") {
    return MATROSKA.filter((id) => win.includes(id));
  }
  if (kind === "iso-bmff (mp4/mov)") {
    const found = [];
    const brand = buf.subarray(8, 12).toString("latin1");
    if (/^[\x20-\x7e]{4}$/.test(brand)) found.push(`ftyp brand ${brand}`);
    for (const four of MP4) {
      // A sample entry is `<size><fourcc>`; the fourcc sits inside `stsd`, so scanning the
      // header window names it without walking the box tree.
      const at = win.indexOf(four, 12);
      if (at > 0) {
        found.push(`sample entry ${four} at +${at}`);
        break;
      }
    }
    return found;
  }
  return [];
}

const files = process.argv.slice(2);
if (!files.length) {
  console.log("not measured: no file named. Usage: node tools\\codec-id.js <file> [<file> …]");
  process.exit(4);
}

let failed = 0;
for (const p of files) {
  let buf;
  try {
    buf = fs.readFileSync(p);
  } catch (e) {
    failed += 1;
    console.log(`${p}  unreadable: ${e.message}`);
    continue;
  }
  const kind = container(buf);
  const names = declared(buf, kind);
  console.log(
    `${p}  ${buf.length} B  container=${kind}  declared=${names.length ? names.join(", ") : "(no codec identifier in the header window)"}`,
  );
}
process.exit(failed ? 1 : 0);
