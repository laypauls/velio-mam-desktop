//! 16 kHz mono s16le WAV 조각 내기 - 언어 감지 표본용.
//!
//! whisper.cpp 는 언어 감지 때 `-ot` 를 무시하고 항상 파일 맨 앞 30초를 본다. 그래서 표본 구간을 별도 WAV 로 잘라
//! 넘긴다. RIFF 청크를 파싱해 `fmt `/`data` 를 찾는다(ffmpeg 가 `LIST` 청크를 앞에 넣을 수 있어 44바이트 헤더를
//! 가정하지 않는다). 파일 전체를 메모리에 올리지 않는다.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// 16 kHz mono s16le = 32 바이트/ms.
const BYTES_PER_MS: u64 = 32;
/// 청크 순회 상한 (손상 파일에서 무한 순회 방지).
const MAX_CHUNKS: usize = 64;

/// `data` 청크의 PCM 위치.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Pcm {
    pub offset: u64,
    pub len: u64,
}

/// `fmt ` 가 PCM·1채널·16000 Hz·16비트일 때만 `data` 위치를 돌려준다. 그 밖이면 `None`.
pub(super) fn locate_pcm<R: Read + Seek>(r: &mut R, file_len: u64) -> Option<Pcm> {
    let mut head = [0u8; 12];
    r.seek(SeekFrom::Start(0)).ok()?;
    r.read_exact(&mut head).ok()?;
    if &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12u64;
    let mut fmt_ok = false;
    for _ in 0..MAX_CHUNKS {
        let mut ch = [0u8; 8];
        r.seek(SeekFrom::Start(pos)).ok()?;
        r.read_exact(&mut ch).ok()?;
        let size = u64::from(u32::from_le_bytes([ch[4], ch[5], ch[6], ch[7]]));
        let body = pos + 8;
        match &ch[0..4] {
            b"fmt " => {
                if size < 16 {
                    return None;
                }
                let mut f = [0u8; 16];
                r.read_exact(&mut f).ok()?;
                let tag = u16::from_le_bytes([f[0], f[1]]);
                let chans = u16::from_le_bytes([f[2], f[3]]);
                let rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
                let bits = u16::from_le_bytes([f[14], f[15]]);
                fmt_ok = tag == 1 && chans == 1 && rate == 16_000 && bits == 16;
                if !fmt_ok {
                    return None;
                }
            }
            b"data" => {
                if !fmt_ok || body > file_len {
                    return None;
                }
                let avail = file_len - body;
                // 크기 0·0xFFFFFFFF(스트리밍 헤더)·파일 초과는 파일 끝까지로 본다
                let len = if size == 0 || size > avail {
                    avail
                } else {
                    size
                };
                return Some(Pcm { offset: body, len });
            }
            _ => {}
        }
        pos = body.checked_add(size)?.checked_add(size & 1)?;
        if pos >= file_len {
            return None;
        }
    }
    None
}

/// `src` 의 PCM 에서 `start_ms` 부터 최대 `window_ms` 를 잘라 최소 44바이트 헤더와 함께 `dst` 에 쓴다.
/// 시작이 PCM 끝 이후이면 `InvalidInput`.
pub(super) fn write_slice(
    src: &Path,
    pcm: Pcm,
    start_ms: u64,
    window_ms: u64,
    dst: &Path,
) -> io::Result<()> {
    let start = start_ms.saturating_mul(BYTES_PER_MS);
    if start >= pcm.len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "slice start past end",
        ));
    }
    let len = window_ms.saturating_mul(BYTES_PER_MS).min(pcm.len - start) & !1;
    let mut f = File::open(src)?;
    f.seek(SeekFrom::Start(pcm.offset + start))?;
    let mut out = File::create(dst)?;
    out.write_all(&header(len as u32))?;
    io::copy(&mut f.take(len), &mut out)?;
    out.flush()
}

fn header(data_len: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + data_len).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes());
    h[22..24].copy_from_slice(&1u16.to_le_bytes());
    h[24..28].copy_from_slice(&16_000u32.to_le_bytes());
    h[28..32].copy_from_slice(&32_000u32.to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data_len.to_le_bytes());
    h
}

/// 시험·통합 시험용: 헤더 + (선택) LIST 청크 + PCM 으로 WAV 바이트를 만든다.
#[cfg(test)]
pub(super) fn build_wav(rate: u32, chans: u16, with_list: bool, pcm: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&chans.to_le_bytes());
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&(rate * 2 * u32::from(chans)).to_le_bytes());
    v.extend_from_slice(&(2 * chans).to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    if with_list {
        v.extend_from_slice(b"LIST");
        v.extend_from_slice(&5u32.to_le_bytes()); // 홀수 크기 -> 패딩 1바이트
        v.extend_from_slice(b"INFOx\0");
    }
    v.extend_from_slice(b"data");
    v.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    v.extend_from_slice(pcm);
    v
}

#[cfg(test)]
mod tests {
    //! 분류: Happy / Boundary / Validation.
    use super::*;
    use std::io::Cursor;

    fn pcm_bytes(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn t_stt_detect_12_locates_data_with_and_without_list_chunk() {
        let pcm = pcm_bytes(64_000);
        for list in [false, true] {
            let w = build_wav(16_000, 1, list, &pcm);
            let got = locate_pcm(&mut Cursor::new(&w), w.len() as u64).unwrap();
            assert_eq!(got.len, 64_000, "list={list}");
            assert_eq!(&w[got.offset as usize..][..8], &pcm[..8], "list={list}");
        }
    }

    #[test]
    fn t_stt_detect_13_rejects_other_formats_and_garbage() {
        let pcm = pcm_bytes(1000);
        for w in [
            build_wav(44_100, 1, false, &pcm),
            build_wav(16_000, 2, false, &pcm),
            b"RIFX0000WAVE".to_vec(),
            Vec::new(),
            b"RIFF\0\0\0\0WAVEfmt ".to_vec(),
        ] {
            assert_eq!(locate_pcm(&mut Cursor::new(&w), w.len() as u64), None);
        }
    }

    #[test]
    fn t_stt_detect_14_oversized_data_size_is_clamped_to_file() {
        let pcm = pcm_bytes(1000);
        let mut w = build_wav(16_000, 1, false, &pcm);
        let at = w.len() - 1000 - 4;
        w[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        let got = locate_pcm(&mut Cursor::new(&w), w.len() as u64).unwrap();
        assert_eq!(got.len, 1000);
    }

    #[test]
    fn t_stt_detect_15_slice_copies_exact_range_with_fresh_header() {
        let dir = tempfile::tempdir().unwrap();
        let pcm = pcm_bytes(32_000 * 5); // 5 s
        for list in [false, true] {
            let src = dir.path().join("src.wav");
            let w = build_wav(16_000, 1, list, &pcm);
            std::fs::write(&src, &w).unwrap();
            let p = locate_pcm(&mut Cursor::new(&w), w.len() as u64).unwrap();
            let dst = dir.path().join("s.wav");

            write_slice(&src, p, 1000, 2000, &dst).unwrap();

            let got = std::fs::read(&dst).unwrap();
            assert_eq!(got.len(), 44 + 64_000, "list={list}");
            assert_eq!(&got[44..], &pcm[32_000..96_000], "list={list}");
            let again = locate_pcm(&mut Cursor::new(&got), got.len() as u64).unwrap();
            assert_eq!((again.offset, again.len), (44, 64_000));
        }
    }

    #[test]
    fn t_stt_detect_16_slice_is_clamped_at_end_and_rejects_start_past_end() {
        let dir = tempfile::tempdir().unwrap();
        let pcm = pcm_bytes(32_000); // 1 s
        let src = dir.path().join("src.wav");
        let w = build_wav(16_000, 1, false, &pcm);
        std::fs::write(&src, &w).unwrap();
        let p = locate_pcm(&mut Cursor::new(&w), w.len() as u64).unwrap();
        let dst = dir.path().join("s.wav");

        write_slice(&src, p, 500, 30_000, &dst).unwrap();
        assert_eq!(std::fs::read(&dst).unwrap().len(), 44 + 16_000);
        let e = write_slice(&src, p, 1000, 30_000, &dst).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
    }
}
