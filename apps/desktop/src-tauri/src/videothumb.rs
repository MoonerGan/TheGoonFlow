//! #16: first-frame thumbnails for videos.
//!
//! The decoder decision (DESIGN D18): no vendored FFmpeg and no pure-Rust
//! decoder gamble. We ask the Shell's thumbnail provider (Media Foundation) —
//! the exact path Explorer uses — and copy the returned bitmap into RGBA. Best
//! effort: no frame, no thumbnail; the item still stores and plays.
//!
//! What this file used to assert — "Windows itself ships decoders for everything
//! this library meets (H.264/HEVC MP4, VP8/VP9 WebM)" — was never measured, and
//! the sentence built on it ("Windows has no codec for that format") shipped as
//! a toast about a file nobody had probed. #74 is the measurement. Measured on
//! 2026-12-20 by `first_frame_matrix` below, in this code path: on fixtures this
//! test writes itself (a synthetic uncompressed-RGB AVI, the same file cut at
//! 40 %, a `ftyp`-only mp4, an empty file, an HTML page named `.mp4`), and on
//! files Windows and Visual Studio ship — three avc1 mp4s gave a frame, two of
//! three V_VP9 mkv files gave no frame and one gave a frame. HEVC/H.265, VP8 and
//! AV1 are **not measured**: no file supplied here carried them, a container cannot be
//! written from bytes without an encoder and this machine has none, and reading the header of
//! every video file found under `C:\Windows`, `C:\Program Files`, `C:\Program Files (x86)` and
//! `C:\ProgramData` named none of them (35 files: 26 `avc1`, 6 `V_VP9`, 3 stubs naming no
//! container). `GOON_FF_DIR` takes a folder of real files and measures them the same way.
//!
//! Remote/vault videos are spilled to a temp file first (the handler takes a
//! path), which is decrypted bytes on disk: an invariant hole #74 owns and has
//! not closed. `video::FrameSource` removes the file on every way out of the call, and
//! `video.rs`'s `the_temp_spill_goes_back_the_way_it_came` pins that.

/// RGBA pixels of the first frame, row order top-down.
pub struct Frame {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

pub fn first_frame(path: &std::path::Path) -> Option<Frame> {
    #[cfg(windows)]
    {
        win::first_frame(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::path::Path;
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{
        BHID_ThumbnailHandler, IShellItem, IThumbnailProvider, SHCreateItemFromParsingName,
        WTS_ALPHATYPE,
    };

    use super::Frame;

    /// Uninitialize COM only if we initialized it on this thread.
    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() }
            }
        }
    }

    pub fn first_frame(path: &Path) -> Option<Frame> {
        // If the thread already has COM in another model we just don't own
        // teardown; any harder failure means no thumbnail.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let owned = hr.is_ok();
        if !owned && hr.0 != -2147417823 {
            // -2147417823 == RPC_E_CHANGED_MODE (0x80010106)
            return None;
        }
        let _guard = ComGuard(owned);
        let wide: Vec<u16> = path
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe { inner(&wide) }
    }

    unsafe fn inner(wide: &[u16]) -> Option<Frame> {
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
        let provider: IThumbnailProvider = item.BindToHandler(None, &BHID_ThumbnailHandler).ok()?;

        let mut hbmp = HBITMAP::default();
        let mut alpha = WTS_ALPHATYPE(0);
        provider.GetThumbnail(360, &mut hbmp, &mut alpha).ok()?;
        if hbmp.0.is_null() {
            return None;
        }

        let mut bm = BITMAP {
            bmType: 0,
            bmWidth: 0,
            bmHeight: 0,
            bmWidthBytes: 0,
            bmPlanes: 0,
            bmBitsPixel: 0,
            bmBits: std::ptr::null_mut(),
        };
        if GetObjectW(
            HGDIOBJ(hbmp.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut BITMAP as *mut c_void),
        ) == 0
        {
            let _ = DeleteObject(HGDIOBJ(hbmp.0));
            return None;
        }
        let w = bm.bmWidth.max(0) as u32;
        let h = bm.bmHeight.max(0) as u32;
        if w == 0 || h == 0 || w > 8192 || h > 8192 {
            let _ = DeleteObject(HGDIOBJ(hbmp.0));
            return None;
        }

        // Copy pixels ourselves: force 32bpp BGRA top-down, then flip to RGBA.
        let hdc = GetDC(None);
        let mut out = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // negative = top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0u8; w as usize * h as usize * 4];
        let lines = GetDIBits(
            hdc,
            hbmp,
            0,
            h,
            Some(buf.as_mut_ptr().cast()),
            &mut out,
            DIB_RGB_COLORS,
        );
        let _ = ReleaseDC(None, hdc);
        let _ = DeleteObject(HGDIOBJ(hbmp.0));
        if lines == 0 {
            return None;
        }

        let mut rgba = buf;
        for p in rgba.as_chunks_mut::<4>().0 {
            p.swap(0, 2); // BGR → RGB
            p[3] = 255; // video frames carry no alpha
        }
        Some(Frame {
            rgba,
            width: w,
            height: h,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Scratch this test made and nothing else, removed when the test ends —
    /// including when it panics (#83's census found 3 188 `goon*` entries in `%TEMP%`, and a
    /// fixture builder that cannot clean up after itself is part of that count, so a fixture builder that cannot clean up after itself is the bug).
    /// `GOON_FF_KEEP=1` keeps it and prints where, which is how a fixture written
    /// here can be handed to another reader (Windows Media Player, Explorer, a
    /// developer tool) to check what this test measured.
    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            if std::env::var("GOON_FF_KEEP").is_ok_and(|v| v == "1") {
                println!("kept: {}", self.0.display());
                return;
            }
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(tag: &str) -> Scratch {
        let d = std::env::temp_dir().join(format!("goon-ff-mtx-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }

    /// A RIFF chunk: tag, **unpadded** length, data, then a pad byte when the data
    /// length is odd (the size field must not count the pad, or the reader stops).
    fn chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = tag.to_vec();
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
        out
    }

    fn list(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut inner = kind.to_vec();
        inner.extend_from_slice(data);
        chunk(b"LIST", &inner)
    }

    fn u32le(v: u32) -> Vec<u8> {
        v.to_le_bytes().to_vec()
    }

    /// An uncompressed-RGB AVI, two frames, written from bytes: no encoder, no
    /// codec, nothing from anyone's library. 64x48 RGB24 is 9 216 B a frame, and
    /// 64*3 is already a multiple of 4, so no rows need padding.
    ///
    /// This is the matrix's **positive control**: raw RGB in an AVI needs no
    /// decoder at all, so if the Shell gives nothing back for *this*, the claim on
    /// this card is about the handler, not about exotic codecs.
    fn avi(w: u32, h: u32, frames: u32) -> Vec<u8> {
        let stride = ((w * 3 + 3) / 4) * 4;
        let frame_len = (stride * h) as usize;

        let mut movi = Vec::new();
        let mut index = Vec::new();
        for i in 0..frames {
            let mut px = Vec::with_capacity(frame_len);
            for y in 0..h {
                for x in 0..w {
                    px.push(((x * 3 + i * 40) % 256) as u8);
                    px.push((y * 5) as u8);
                    px.push(128);
                }
                for _ in (w * 3)..stride {
                    px.push(0);
                }
            }
            // Index offsets count from the 'movi' fourcc, so the first chunk's
            // header sits at 4.
            let off = 4 + movi.len() as u32;
            movi.extend_from_slice(b"00db");
            movi.extend_from_slice(&u32le(frame_len as u32));
            movi.extend_from_slice(&px);
            index.extend_from_slice(&u32le(off));
            index.extend_from_slice(&u32le(frame_len as u32));
            index.extend_from_slice(&0x10u32.to_le_bytes()); // AVIIF_KEYFRAME
            index.extend_from_slice(&i.to_le_bytes());
        }

        let mut avih = Vec::new();
        avih.extend_from_slice(&33_333u32.to_le_bytes()); // microsec per frame
        avih.extend_from_slice(&0u32.to_le_bytes()); // max bytes/sec: unknown
        avih.extend_from_slice(&0u32.to_le_bytes()); // padding granularity
        avih.extend_from_slice(&0x10u32.to_le_bytes()); // AVIF_HASINDEX
        avih.extend_from_slice(&frames.to_le_bytes());
        avih.extend_from_slice(&0u32.to_le_bytes()); // initial frames
        avih.extend_from_slice(&1u32.to_le_bytes()); // streams
        avih.extend_from_slice(&u32le(frame_len as u32)); // suggested buffer
        avih.extend_from_slice(&w.to_le_bytes());
        avih.extend_from_slice(&h.to_le_bytes());
        avih.extend_from_slice(&[0u8; 16]); // reserved

        let mut strh = Vec::new();
        strh.extend_from_slice(b"vids");
        strh.extend_from_slice(&[0u8; 4]); // no handler: raw RGB
        strh.extend_from_slice(&0u32.to_le_bytes()); // flags
        strh.extend_from_slice(&[0u8; 4]); // priority + language
        strh.extend_from_slice(&0u32.to_le_bytes()); // initial frames
        strh.extend_from_slice(&1u32.to_le_bytes()); // scale
        strh.extend_from_slice(&30u32.to_le_bytes()); // rate -> 30 fps
        strh.extend_from_slice(&0u32.to_le_bytes()); // start
        strh.extend_from_slice(&frames.to_le_bytes()); // length
        strh.extend_from_slice(&u32le(frame_len as u32)); // suggested buffer
        strh.extend_from_slice(&u32::MAX.to_le_bytes()); // quality: don't care
        strh.extend_from_slice(&1u32.to_le_bytes()); // sample granularity
        strh.extend_from_slice(&[0u8; 4]); // rcFrame left, top (i16 pairs)
        strh.extend_from_slice(&(w as u16).to_le_bytes());
        strh.extend_from_slice(&(h as u16).to_le_bytes());

        let mut strf = Vec::new(); // BITMAPINFOHEADER, 40 bytes, BI_RGB
        strf.extend_from_slice(&40u32.to_le_bytes());
        strf.extend_from_slice(&w.to_le_bytes());
        strf.extend_from_slice(&(h as i32).to_le_bytes()); // positive = bottom-up
        strf.extend_from_slice(&1u16.to_le_bytes()); // planes
        strf.extend_from_slice(&24u16.to_le_bytes()); // bit count
        strf.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        strf.extend_from_slice(&u32le(frame_len as u32));
        strf.extend_from_slice(&[0u8; 16]); // pel/metre, colours used, colours important

        let strl = list(
            b"strl",
            &[chunk(b"strh", &strh), chunk(b"strf", &strf)].concat(),
        );
        let hdrl = list(b"hdrl", &[chunk(b"avih", &avih), strl].concat());
        let movi = list(b"movi", &movi);
        let idx1 = chunk(b"idx1", &index);
        let body = [
            &b"AVI "[..],
            hdrl.as_slice(),
            movi.as_slice(),
            idx1.as_slice(),
        ]
        .concat();
        chunk(b"RIFF", &body)
    }

    /// A `ftyp` box and nothing after it: the shape the store path's own fixtures
    /// use, and a real shape from an interrupted download.
    fn ftyp_only() -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&20u32.to_le_bytes());
        v.extend_from_slice(b"ftyp");
        v.extend_from_slice(b"isom");
        v.extend_from_slice(&0u32.to_le_bytes()); // minor version
        v.extend_from_slice(b"isom"); // compatible brand
        v
    }

    const HTML: &[u8] = b"<!doctype html><html><title>Verify you are human</title></html>";

    /// What the handler said about one file, timed. Never a panic: the Shell
    /// handler is handed whatever bytes a host answered with, and a thumbnail
    /// cannot be allowed to take the app down (#74's "never panic on a bad file").
    fn probe(file: &std::path::Path) -> (String, u128) {
        let bytes = std::fs::read(file).unwrap_or_default();
        let sniff = goon_core::media::detect_video_mime(&bytes)
            .map(|m| m.replacen("video/", "", 1))
            .unwrap_or_else(|| "not a video".into());
        let t = std::time::Instant::now();
        let verdict = match first_frame(file) {
            Some(f) => format!("frame {}x{}", f.width, f.height),
            None => "no frame".into(),
        };
        (format!("{sniff} · {verdict}"), t.elapsed().as_millis())
    }

    /// The junk rows, run every time the suite runs: whatever the codecs on a
    /// machine are, bytes that hold no video must not produce a frame and must not
    /// take the process down. Cheap (four handler calls) and it does not depend on
    /// which decoders this Windows happens to have.
    #[test]
    fn junk_never_becomes_a_frame_and_never_panics() {
        let s = scratch("junk");
        let cases: [(&str, Vec<u8>); 4] = [
            ("empty.mp4", Vec::new()),
            ("header-only.mp4", ftyp_only()),
            ("interstitial.mp4", HTML.to_vec()),
            ("random.mp4", (0..512u32).map(|i| (i * 37) as u8).collect()),
        ];
        for (name, bytes) in cases {
            let p = s.0.join(name);
            std::fs::write(&p, bytes).unwrap();
            let (said, ms) = probe(&p);
            println!("{name:<18} {said}  {ms} ms");
            assert!(
                said.ends_with("no frame"),
                "{name}: expected no frame, got {said}"
            );
        }
    }

    /// #74 step 2: the format matrix, run by hand.
    ///
    /// `GOON_FF_DIR=<folder> cargo test -p goonflow-desktop --lib -- --ignored
    ///  --nocapture first_frame_matrix`
    ///
    /// Rows fall into two groups and the run prints them in that order. The
    /// **synthetic** rows are fixtures this test writes from bytes, so they need
    /// no encoder and carry nothing from anyone's library; they are the ones that
    /// can be re-run on any machine. The **supplied** rows are whatever files
    /// `GOON_FF_DIR` holds.
    ///
    /// A row prints the **container the app sniffed** (`mp4`, `webm`), not the
    /// codec inside it — the app never reads the codec, so neither does this row.
    /// Codec names for the supplied files came from reading each file's own header
    /// (Matroska `CodecID`, mp4 sample entry) and are recorded beside the results
    /// in `docs/TESTING.md` item 56. A codec no supplied file carried stays not
    /// measured: it does not print as passing, and it does not print as failing.
    ///
    /// Measured 2026-12-20 with `GOON_FF_DIR` pointed at copies of files Windows
    /// and Visual Studio ship (the Settings app's HDR/SDR/EDR calibration clips,
    /// which declare `V_VP9`, and VS Build Tools walkthrough clips, which declare
    /// `avc1`) — copies in this harness's own scratch folder, read there, removed
    /// afterwards; nothing was opened inside `C:\Windows`, and nothing from the
    /// operator's library was used.
    #[test]
    #[ignore]
    fn first_frame_matrix() {
        let s = scratch("matrix");
        let full = avi(64, 48, 2);
        println!(
            "\n--- the app's own path: videothumb::first_frame, Shell thumbnail provider, 360 px ---"
        );

        let mut rows = Vec::new();
        for (name, bytes) in [
            ("synth-avi-rgb24.avi", full.clone()),
            (
                "truncated-40pct.avi",
                full[..(full.len() as f64 * 0.4) as usize].to_vec(),
            ),
            ("header-only.mp4", ftyp_only()),
            ("empty.mp4", Vec::new()),
            ("interstitial-as-mp4.mp4", HTML.to_vec()),
        ] {
            let p = s.0.join(name);
            std::fs::write(&p, &bytes).unwrap();
            rows.push((name.to_string(), p, bytes.len()));
        }
        if let Some(dir) = std::env::var("GOON_FF_DIR").ok().filter(|d| !d.is_empty()) {
            let mut read = match std::fs::read_dir(&dir) {
                Ok(rd) => rd
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_file())
                    .collect::<Vec<_>>(),
                Err(e) => {
                    println!("GOON_FF_DIR={dir} could not be read: {e}");
                    Vec::new()
                }
            };
            read.sort();
            for p in read {
                let len = std::fs::metadata(&p).map(|m| m.len() as usize).unwrap_or(0);
                rows.push((
                    p.file_name().unwrap_or_default().to_string_lossy().into(),
                    p,
                    len,
                ));
            }
        }

        let mut no_frames = 0;
        for (name, p, len) in &rows {
            let (said, ms) = probe(p);
            println!("{name:<26} {len:>10} B  {said:<28} {ms:>6} ms");
            if said.ends_with("no frame") {
                no_frames += 1;
            }
            // A handler that hangs on a cut file is the failure mode the card
            // worries about; 30 s is far above the ~50 ms the healthy rows take.
            assert!(ms < 30_000, "{name} took {ms} ms in the thumbnail handler");
        }
        println!(
            "rows {} · no frame {} · frame {}",
            rows.len(),
            no_frames,
            rows.len() - no_frames
        );
        println!(
            "not measured: hevc/h265, vp8, av1 — no file supplied here carried them, and none \
             can be written from bytes without an encoder. A row names the container the app \
             sniffed, not the codec inside it; the codec of a supplied file is read from that \
             file's own header, not from this run."
        );

        // The rows that must hold on any machine, whatever codecs it has.
        let said = probe(&s.0.join("interstitial-as-mp4.mp4")).0;
        assert!(
            said.ends_with("no frame"),
            "an HTML page gave a frame: {said}"
        );
        let said = probe(&s.0.join("empty.mp4")).0;
        assert!(
            said.ends_with("no frame"),
            "an empty file gave a frame: {said}"
        );
        let said = probe(&s.0.join("truncated-40pct.avi")).0;
        assert!(
            said.ends_with("no frame") || said.starts_with("video/x-msvideo"),
            "a cut AVI sniffed wrong: {said}"
        );
    }

    /// Not automated — needs a real video file. Run by hand against any mp4:
    /// `GOON_FF_PATH=D:\example\clip.mp4 cargo test -p goonflow-desktop --lib -- --ignored --nocapture ff_live`
    ///
    /// Missing input here means **skip**, not fail: unlike the f95 probes (where a
    /// silent skip is exactly how #46 hid for a release), nothing is being claimed
    /// about the product when there is no video on this machine — only that one of
    /// five live probes cannot run. Keeping it a skip is what makes "run every
    /// `#[ignore]`d probe in one command" a usable check.
    #[test]
    #[ignore]
    fn first_frame_live_probe() {
        let Ok(p) = std::env::var("GOON_FF_PATH") else {
            eprintln!(
                "GOON_FF_PATH not set - no video file to grab a frame from, \
                 so this probe is skipped (not a failure)"
            );
            return;
        };
        let f = first_frame(std::path::Path::new(&p)).expect("no frame extracted");
        println!(
            "frame {}x{}, {} bytes RGBA",
            f.width,
            f.height,
            f.rgba.len()
        );
        assert!(f.width > 0 && f.height > 0);
    }
}
